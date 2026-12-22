//! Loopback-only HTTP listener for the Spicetify extension in `spicetify/auri.js`, which
//! posts Spotify's own synced lyrics and playback position for the track it is playing.

use crate::domain::{BridgeClock, BridgeTrack, LyricsBridgePort};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Also written in `spicetify/auri.js`.
const PORT: u16 = 47921;
/// Browsers always send `Origin` and pages cannot forge it, so no website can feed lyrics in.
const SPOTIFY_ORIGIN: &str = "https://xpui.app.spotify.com";
const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
/// One client is served at a time, so a stalled one must not hold the listener.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Received {
    track: Option<Arc<BridgeTrack>>,
    clock: Option<(BridgeClock, Instant)>,
}

type Latest = Arc<Mutex<Received>>;
type WakeCb = Arc<Mutex<Option<Box<dyn Fn() + Send + Sync>>>>;

pub struct SpotifyBridge {
    latest: Latest,
    wake: WakeCb,
}

impl SpotifyBridge {
    /// A taken port leaves the bridge silent, so the online providers are used.
    pub fn start() -> Self {
        let latest = Latest::default();
        let wake: WakeCb = Arc::new(Mutex::new(None));
        match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) {
            Ok(listener) => listen(listener, Arc::clone(&latest), Arc::clone(&wake)),
            Err(err) => eprintln!("Spotify bridge disabled: {err}"),
        }
        Self { latest, wake }
    }
}

impl LyricsBridgePort for SpotifyBridge {
    fn latest(&self) -> Option<Arc<BridgeTrack>> {
        self.latest.lock().ok()?.track.clone()
    }

    fn clock(&self) -> Option<(BridgeClock, i64)> {
        let guard = self.latest.lock().ok()?;
        let (clock, at) = guard.clock.as_ref()?;
        Some((clock.clone(), at.elapsed().as_millis() as i64))
    }

    fn set_wake_callback(&self, cb: Box<dyn Fn() + Send + Sync>) {
        if let Ok(mut guard) = self.wake.lock() {
            *guard = Some(cb);
        }
    }
}

fn notify_wake(wake: &WakeCb) {
    if let Ok(guard) = wake.lock() {
        if let Some(cb) = guard.as_ref() {
            cb();
        }
    }
}

fn listen(listener: TcpListener, latest: Latest, wake: WakeCb) {
    std::thread::spawn(move || {
        // The extension re-posts the same song; keeping the same Arc avoids rebuilding it.
        let mut last_body = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let Some((path, body)) = serve(&mut stream) else {
                continue;
            };
            if path == Path::Position {
                if let Ok(clock) = serde_json::from_slice::<BridgeClock>(&body) {
                    if let Ok(mut guard) = latest.lock() {
                        guard.clock = Some((clock, Instant::now()));
                    }
                    notify_wake(&wake);
                }
                continue;
            }
            if body == last_body {
                continue;
            }
            if let Ok(track) = serde_json::from_slice::<BridgeTrack>(&body) {
                if let Ok(mut guard) = latest.lock() {
                    guard.track = Some(Arc::new(track));
                    last_body = body;
                }
                notify_wake(&wake);
            }
        }
    });
}

fn respond(stream: &mut TcpStream, status: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n\
         Access-Control-Allow-Origin: {SPOTIFY_ORIGIN}\r\n\
         Access-Control-Allow-Methods: POST\r\n\
         Access-Control-Allow-Headers: content-type\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Path {
    Lyrics,
    Position,
}

/// Answers one request and returns the path and body of an accepted post.
fn serve(stream: &mut TcpStream) -> Option<(Path, Vec<u8>)> {
    stream.set_read_timeout(Some(REQUEST_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT)).ok()?;
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut read_more = |stream: &mut TcpStream, data: &mut Vec<u8>| {
        if Instant::now() > deadline {
            return None;
        }
        let n = stream.read(&mut chunk).ok().filter(|&n| n > 0)?;
        data.extend_from_slice(&chunk[..n]);
        Some(())
    };

    let header_len = loop {
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if data.len() > MAX_HEADER_BYTES {
            return None;
        }
        read_more(stream, &mut data)?;
    };

    let head = std::str::from_utf8(&data[..header_len]).ok()?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut origin = None;
    let mut body_len = 0usize;
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        if name.eq_ignore_ascii_case("origin") {
            origin = Some(value.trim());
        } else if name.eq_ignore_ascii_case("content-length") {
            body_len = value.trim().parse().ok()?;
        }
    }

    if origin != Some(SPOTIFY_ORIGIN) {
        respond(stream, "403 Forbidden");
        return None;
    }
    let mut request = request_line.split(' ');
    let method = request.next();
    let path = match request.next() {
        Some("/lyrics") => Path::Lyrics,
        Some("/position") => Path::Position,
        _ => {
            respond(stream, "404 Not Found");
            return None;
        }
    };
    if method == Some("OPTIONS") {
        respond(stream, "204 No Content");
        return None;
    }
    if method != Some("POST") {
        respond(stream, "404 Not Found");
        return None;
    }
    if body_len > MAX_BODY_BYTES {
        respond(stream, "413 Content Too Large");
        return None;
    }

    while data.len() < header_len + body_len {
        read_more(stream, &mut data)?;
    }
    respond(stream, "204 No Content");
    Some((path, data[header_len..header_len + body_len].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn post(addr: SocketAddr, origin: &str, body: &str) -> String {
        post_to(addr, "/lyrics", origin, body)
    }

    fn post_to(addr: SocketAddr, path: &str, origin: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        reply
    }

    #[test]
    fn accepts_lyrics_from_spotify_only() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let bridge = SpotifyBridge {
            latest: Latest::default(),
            wake: Arc::new(Mutex::new(None)),
        };
        listen(listener, Arc::clone(&bridge.latest), Arc::clone(&bridge.wake));
        let body = r#"{"title":"T","artist":"A","duration":200.5,"syncedLyrics":"[00:01.00]Hi"}"#;

        // A refused post may be reset before its reply is read, so only the effect is checked.
        post(addr, "https://evil.example", body);
        assert!(post(addr, SPOTIFY_ORIGIN, "not json").starts_with("HTTP/1.1 204"));
        assert!(bridge.latest().is_none());

        assert!(post(addr, SPOTIFY_ORIGIN, body).starts_with("HTTP/1.1 204"));
        // The next request is only served once the previous one has been stored.
        post(addr, SPOTIFY_ORIGIN, body);
        let first = bridge.latest().unwrap();
        assert_eq!((first.title.as_str(), first.record.duration), ("T", Some(200.5)));
        post(addr, SPOTIFY_ORIGIN, body);
        assert!(Arc::ptr_eq(&first, &bridge.latest().unwrap()));

        let clock = r#"{"title":"T","artist":"A","positionMs":1500,"isPlaying":true}"#;
        post_to(addr, "/position", SPOTIFY_ORIGIN, clock);
        post(addr, SPOTIFY_ORIGIN, body);
        assert_eq!(bridge.clock().unwrap().0.position_ms, 1500);
        // A position post must not disturb the stored lyrics.
        assert!(Arc::ptr_eq(&first, &bridge.latest().unwrap()));
    }
}
