use crate::domain::matching::{match_track, search_query, MatchRank};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::{json, Value};
use std::time::Duration;

const SEARCH_URL: &str = "https://u.y.qq.com/cgi-bin/musicu.fcg";
const LYRIC_URL: &str = "https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg";

pub struct QqMusicLyricsAdapter {
    agent: ureq::Agent,
}

impl QqMusicLyricsAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(8))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Auri/1.1")
            .build();
        Self { agent }
    }

    fn search_songs(&self, query: &str) -> Result<Vec<Song>, String> {
        let payload = json!({
            "comm": { "ct": "19", "cv": "1859", "uin": "0" },
            "req": {
                "method": "DoSearchForQQMusicDesktop",
                "module": "music.search.SearchCgiService",
                "param": {
                    "grp": 1,
                    "num_per_page": 8,
                    "page_num": 1,
                    "query": query,
                    "search_type": 0
                }
            }
        });
        let val: Value = self
            .agent
            .post(SEARCH_URL)
            .set("Referer", "https://y.qq.com/")
            .send_json(payload)
            .map_err(|e| format!("QQ Music search failed: {e}"))?
            .into_json()
            .map_err(|e| format!("QQ Music search JSON decode failed: {e}"))?;

        Ok(parse_search_songs(&val))
    }

    fn fetch_lyric_by_mid(&self, song_mid: &str) -> Result<Value, String> {
        self.agent
            .get(LYRIC_URL)
            .set("Referer", "https://y.qq.com/")
            .query("songmid", song_mid)
            .query("format", "json")
            .query("nobase64", "1")
            .call()
            .map_err(|e| format!("QQ Music lyric fetch failed: {e}"))?
            .into_json()
            .map_err(|e| format!("QQ Music lyric JSON decode failed: {e}"))
    }
}

struct Song {
    mid: String,
    duration_sec: f64,
    title: String,
    artists: String,
}

fn parse_search_songs(val: &Value) -> Vec<Song> {
    let Some(list) = val
        .get("req")
        .and_then(|r| r.get("data"))
        .and_then(|d| d.get("body"))
        .and_then(|b| b.get("song"))
        .and_then(|s| s.get("list"))
        .and_then(|l| l.as_array())
    else {
        return Vec::new();
    };

    list.iter()
        .filter_map(|s| {
            let mid = s.get("mid").and_then(|v| v.as_str())?.trim();
            if mid.is_empty() {
                return None;
            }
            let title = s
                .get("name")
                .or_else(|| s.get("title"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let duration_sec = s.get("interval").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let artists = s
                .get("singer")
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| p.get("name").and_then(|n| n.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            Some(Song {
                mid: mid.to_string(),
                duration_sec,
                title,
                artists,
            })
        })
        .collect()
}

fn parse_lyric_response(val: &Value, duration_sec: Option<f64>) -> Option<LyricsRecord> {
    let lyric = val
        .get("lyric")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;

    let has_timestamps = lyric.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with('[') && t.chars().nth(1).is_some_and(|c| c.is_ascii_digit())
    });

    Some(if has_timestamps {
        LyricsRecord {
            duration: duration_sec,
            synced_lyrics: Some(lyric.to_string()),
            source: LyricsSource::QqMusic,
            ..Default::default()
        }
    } else {
        LyricsRecord {
            duration: duration_sec,
            plain_lyrics: Some(lyric.to_string()),
            source: LyricsSource::QqMusic,
            ..Default::default()
        }
    })
}

impl LyricsProviderPort for QqMusicLyricsAdapter {
    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        _album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        let songs = self.search_songs(&search_query(track_name, artist_name))?;
        let mut ranked: Vec<(MatchRank, Song)> = songs
            .into_iter()
            .filter_map(|s| {
                let rank = match_track(
                    (track_name, artist_name, duration_sec),
                    (&s.title, &s.artists, s.duration_sec),
                )?;
                Some((rank, s))
            })
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);

        let mut records = Vec::new();
        for (_, song) in ranked.into_iter().take(3) {
            let rec_dur = (song.duration_sec > 0.0).then_some(song.duration_sec);
            match self.fetch_lyric_by_mid(&song.mid) {
                Ok(val) => {
                    if let Some(rec) = parse_lyric_response(&val, rec_dur) {
                        records.push(LyricsRecord {
                            track_name: Some(song.title),
                            artist_name: Some(song.artists),
                            ..rec
                        });
                    }
                }
                Err(e) if records.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_qqmusic_search_and_lrc_response() {
        let search_json = json!({
            "req": {
                "data": {
                    "body": {
                        "song": {
                            "list": [{
                                "mid": "0039MnYb0qxYhV",
                                "name": "Night Song",
                                "interval": 214,
                                "singer": [{ "name": "Artist A" }, { "name": "Artist B" }]
                            }]
                        }
                    }
                }
            }
        });
        let songs = parse_search_songs(&search_json);
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].mid, "0039MnYb0qxYhV");
        assert_eq!(songs[0].title, "Night Song");
        assert_eq!(songs[0].artists, "Artist A, Artist B");
        assert_eq!(songs[0].duration_sec, 214.0);

        let lyric_json = json!({ "lyric": "[00:12.34]Hello world\n[00:16.00]Second line" });
        let rec = parse_lyric_response(&lyric_json, Some(214.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::QqMusic);
        assert!(rec.synced_lyrics.is_some());
        assert!(rec.plain_lyrics.is_none());
    }
}
