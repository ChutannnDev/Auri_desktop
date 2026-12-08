use crate::domain::matching::{match_track, search_query, MatchRank};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::Value;
use std::time::Duration;

const SEARCH_URL: &str = "https://music.163.com/api/search/get";
const LYRIC_URL: &str = "https://music.163.com/api/song/lyric";

pub struct NeteaseLyricsAdapter {
    agent: ureq::Agent,
}

impl NeteaseLyricsAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(8))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Auri/0.2")
            .build();
        Self { agent }
    }

    fn search_songs(&self, query: &str) -> Result<Vec<Song>, String> {
        let val: Value = self
            .agent
            .get(SEARCH_URL)
            .set("Referer", "https://music.163.com/")
            .query("s", query)
            .query("type", "1")
            .query("limit", "8")
            .call()
            .map_err(|e| format!("NetEase search failed: {e}"))?
            .into_json()
            .map_err(|e| format!("NetEase search JSON decode failed: {e}"))?;

        Ok(parse_search_songs(&val))
    }

    fn fetch_lyric_by_id(&self, song_id: u64) -> Result<Value, String> {
        self.agent
            .get(LYRIC_URL)
            .set("Referer", "https://music.163.com/")
            .query("id", &song_id.to_string())
            .query("lv", "1")
            .query("yv", "1")
            .call()
            .map_err(|e| format!("NetEase lyric fetch failed: {e}"))?
            .into_json()
            .map_err(|e| format!("NetEase lyric JSON decode failed: {e}"))
    }
}

struct Song {
    id: u64,
    duration_sec: f64,
    title: String,
    artists: String,
}

fn parse_search_songs(val: &Value) -> Vec<Song> {
    let Some(songs) = val
        .get("result")
        .and_then(|r| r.get("songs"))
        .and_then(|s| s.as_array())
    else {
        return Vec::new();
    };
    let name = |v: &Value| v.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();

    songs
        .iter()
        .filter_map(|s| {
            Some(Song {
                id: s.get("id")?.as_u64()?,
                duration_sec: s.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0,
                title: name(s),
                artists: s
                    .get("artists")
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().map(name).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// Word-timed YRC and line-timed LRC are returned as separate candidates: the two are timed
/// independently and YRC is sometimes seconds off.
fn parse_lyric_response(val: &Value, duration_sec: Option<f64>) -> Vec<LyricsRecord> {
    let text = |key: &str| {
        val.get(key)
            .and_then(|l| l.get("lyric"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let record = || LyricsRecord {
        duration: duration_sec,
        source: LyricsSource::Netease,
        ..Default::default()
    };
    let mut out = Vec::new();

    if let Some(yrc) = text("yrc") {
        out.push(LyricsRecord {
            word_lyrics: Some(yrc),
            ..record()
        });
    }
    if let Some(lrc) = text("lrc") {
        let has_timestamps = lrc.lines().any(|line| {
            let t = line.trim_start();
            t.starts_with('[') && t.chars().nth(1).is_some_and(|c| c.is_ascii_digit())
        });
        out.push(if has_timestamps {
            LyricsRecord {
                synced_lyrics: Some(lrc),
                ..record()
            }
        } else {
            LyricsRecord {
                plain_lyrics: Some(lrc),
                ..record()
            }
        });
    }
    out
}

impl LyricsProviderPort for NeteaseLyricsAdapter {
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

        // The same song is often uploaded several times with different (sometimes wrong) timing,
        // so offer a few and let the cross-check choose.
        let mut records = Vec::new();
        for (_, song) in ranked.into_iter().take(3) {
            let rec_dur = (song.duration_sec > 0.0).then_some(song.duration_sec);
            match self.fetch_lyric_by_id(song.id) {
                Ok(val) => records.extend(parse_lyric_response(&val, rec_dur).into_iter().map(
                    |record| LyricsRecord {
                        track_name: Some(song.title.clone()),
                        artist_name: Some(song.artists.clone()),
                        ..record
                    },
                )),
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
    fn parses_netease_search_and_both_lyric_kinds() {
        let search_json: Value = serde_json::json!({
            "result": { "songs": [
                { "id": 123456, "duration": 156000, "name": "Song", "artists": [{ "name": "A" }] }
            ] }
        });
        let songs = parse_search_songs(&search_json);
        assert_eq!((songs[0].id, songs[0].duration_sec), (123456, 156.0));
        assert_eq!(songs[0].artists, "A");

        let lyric_json: Value = serde_json::json!({
            "yrc": { "lyric": "[12340,500](12340,500,0)Hi" },
            "lrc": { "lyric": "[00:12.34]Hi" }
        });
        let records = parse_lyric_response(&lyric_json, Some(156.0));
        assert_eq!(records.len(), 2);
        assert!(records[0].word_lyrics.is_some());
        assert!(records[1].synced_lyrics.is_some());
    }
}
