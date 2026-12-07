use crate::domain::matching::{match_track, same_version, search_query_parts, MatchRank};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::Value;
use std::time::Duration;

const SEARCH_URL: &str = "https://lyrics.kugou.com/search";
const DOWNLOAD_URL: &str = "https://lyrics.kugou.com/download";
const KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];
const MAX_KRC_BYTES: usize = 1024 * 1024;

pub struct KugouLyricsAdapter {
    agent: ureq::Agent,
}

impl KugouLyricsAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(8))
            .user_agent("Auri/0.2")
            .build();
        Self { agent }
    }

    fn search_candidates(
        &self,
        keyword: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<Candidate>, String> {
        let mut req = self
            .agent
            .get(SEARCH_URL)
            .query("ver", "1")
            .query("man", "yes")
            .query("client", "pc")
            .query("keyword", keyword);
        if let Some(dur) = duration_sec.filter(|d| *d > 0.0) {
            req = req.query("duration", &((dur * 1000.0).round() as i64).to_string());
        }
        let val: Value = req
            .call()
            .map_err(|e| format!("Kugou search failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Kugou search JSON decode failed: {e}"))?;
        Ok(parse_candidates(&val))
    }

    fn download_krc(&self, id: &str, accesskey: &str) -> Result<Option<String>, String> {
        let val: Value = self
            .agent
            .get(DOWNLOAD_URL)
            .query("ver", "1")
            .query("client", "pc")
            .query("id", id)
            .query("accesskey", accesskey)
            .query("fmt", "krc")
            .query("charset", "utf8")
            .call()
            .map_err(|e| format!("Kugou download failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Kugou download JSON decode failed: {e}"))?;
        Ok(val.get("content").and_then(|v| v.as_str()).and_then(decode_krc))
    }
}

struct Candidate {
    id: String,
    accesskey: String,
    duration_sec: f64,
    title: String,
    artists: String,
}

fn parse_candidates(val: &Value) -> Vec<Candidate> {
    let Some(arr) = val.get("candidates").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|c| {
            let text = |key: &str| c.get(key).and_then(|v| v.as_str()).map(str::to_string);
            Some(Candidate {
                id: text("id")?,
                accesskey: text("accesskey")?,
                duration_sec: c.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0,
                title: text("song").unwrap_or_default(),
                artists: text("singer").unwrap_or_default(),
            })
        })
        .collect()
}

/// KRC is `krc1` + XOR-obfuscated zlib data, base64 encoded.
fn decode_krc(content: &str) -> Option<String> {
    let bytes = decode_base64(content)?;
    let packed: Vec<u8> = bytes
        .strip_prefix(b"krc1")?
        .iter()
        .zip(KRC_KEY.iter().cycle())
        .map(|(b, k)| b ^ k)
        .collect();
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&packed, MAX_KRC_BYTES).ok()?;
    let text = String::from_utf8(raw).ok()?;
    Some(text.trim_start_matches('\u{feff}').to_string())
}

fn krc_title(krc: &str) -> Option<&str> {
    krc.lines()
        .find_map(|l| l.trim().strip_prefix("[ti:")?.strip_suffix(']'))
        .filter(|t| !t.trim().is_empty())
}

/// The `[language:...]` header is base64 JSON; track type 0 is the romanization.
fn parse_krc_romaji(krc: &str) -> Vec<Vec<String>> {
    let parse = || -> Option<Vec<Vec<String>>> {
        let encoded = krc
            .lines()
            .find_map(|l| l.trim().strip_prefix("[language:")?.strip_suffix(']'))?;
        let val: Value = serde_json::from_slice(&decode_base64(encoded)?).ok()?;
        let track = val
            .get("content")?
            .as_array()?
            .iter()
            .find(|t| t.get("type").and_then(|v| v.as_i64()) == Some(0))?;
        serde_json::from_value(track.get("lyricContent")?.clone()).ok()
    };
    parse().unwrap_or_default()
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

impl LyricsProviderPort for KugouLyricsAdapter {
    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        _album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        // Kugou's lyric search finds many songs only when asked as "Artist - Title".
        let (title, artist) = search_query_parts(track_name, artist_name);
        let candidates = self.search_candidates(&format!("{artist} - {title}"), duration_sec)?;
        let mut ranked: Vec<(MatchRank, Candidate)> = candidates
            .into_iter()
            .filter_map(|c| {
                let rank = match_track(
                    (track_name, artist_name, duration_sec),
                    (&c.title, &c.artists, c.duration_sec),
                )?;
                Some((rank, c))
            })
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);

        for (_, c) in ranked.into_iter().take(6) {
            if let Some(krc) = self.download_krc(&c.id, &c.accesskey)? {
                // The search can list another release's file under the plain title.
                let name = krc_title(&krc).unwrap_or(&c.title).to_string();
                if !same_version(track_name, &name) {
                    continue;
                }
                return Ok(vec![LyricsRecord {
                    track_name: Some(name),
                    artist_name: Some(c.artists.clone()),
                    duration: (c.duration_sec > 0.0).then_some(c.duration_sec),
                    word_romaji: parse_krc_romaji(&krc),
                    word_lyrics: Some(krc),
                    source: LyricsSource::Kugou,
                    ..Default::default()
                }]);
            }
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_base64(data: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
            for i in 0..=chunk.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            }
        }
        out
    }

    #[test]
    fn decodes_krc_and_its_romanization() {
        let header = encode_base64(br#"{"content":[{"type":0,"lyricContent":[["da re "]]}]}"#);
        let plain = format!("[language:{header}]\n[0,100]<0,100,0>x");
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(plain.as_bytes(), 6);
        let mut bytes = b"krc1".to_vec();
        bytes.extend(packed.iter().zip(KRC_KEY.iter().cycle()).map(|(b, k)| b ^ k));

        let krc = decode_krc(&encode_base64(&bytes)).unwrap();
        assert_eq!(krc, plain);
        assert_eq!(parse_krc_romaji(&krc), vec![vec!["da re ".to_string()]]);
    }
}
