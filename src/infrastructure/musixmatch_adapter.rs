use crate::domain::matching::{match_track, search_query_parts};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TOKEN_URL: &str = "https://apic-desktop.musixmatch.com/ws/1.1/token.get";
const MACRO_URL: &str = "https://apic-desktop.musixmatch.com/ws/1.1/macro.subtitles.get";
const APP_ID: &str = "web-desktop-app-v1.0";
const TOKEN_TTL: Duration = Duration::from_secs(600);

pub struct MusixmatchLyricsAdapter {
    agent: ureq::Agent,
    token_cache: Mutex<Option<(String, Instant)>>,
}

impl MusixmatchLyricsAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(8))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Auri/1.1")
            .build();
        Self {
            agent,
            token_cache: Mutex::new(None),
        }
    }

    fn get_token(&self) -> Result<String, String> {
        if let Ok(guard) = self.token_cache.lock() {
            if let Some((tok, fetched_at)) = guard.as_ref() {
                if fetched_at.elapsed() < TOKEN_TTL {
                    return Ok(tok.clone());
                }
            }
        }

        let val: Value = self
            .agent
            .get(TOKEN_URL)
            .set("Cookie", "x-mxm-token-guid=")
            .query("app_id", APP_ID)
            .call()
            .map_err(|e| format!("Musixmatch token fetch failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Musixmatch token JSON decode failed: {e}"))?;

        let token = parse_token_response(&val)?;
        if let Ok(mut guard) = self.token_cache.lock() {
            *guard = Some((token.clone(), Instant::now()));
        }
        Ok(token)
    }

    fn clear_token(&self) {
        if let Ok(mut guard) = self.token_cache.lock() {
            *guard = None;
        }
    }
}

fn parse_token_response(val: &Value) -> Result<String, String> {
    let status = val
        .pointer("/message/header/status_code")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    if status != 200 {
        return Err(format!("Musixmatch token status {status}"));
    }
    let token = val
        .pointer("/message/body/user_token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("UpgradeOnly"))
        .ok_or_else(|| "Musixmatch returned empty or blocked user_token".to_string())?;
    Ok(token.to_string())
}

fn strip_mxm_disclaimer(text: &str) -> String {
    text.lines()
        .take_while(|line| {
            let l = line.trim();
            !l.starts_with("*******") && !l.eq_ignore_ascii_case("...")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn parse_macro_response(
    val: &Value,
    target_title: &str,
    target_artist: &str,
    target_duration: Option<f64>,
) -> Result<Option<LyricsRecord>, String> {
    let status = val
        .pointer("/message/header/status_code")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    if status == 401 {
        return Err("Musixmatch unauthorized (401)".to_string());
    }
    if status != 200 {
        return Ok(None);
    }

    let Some(calls) = val.pointer("/message/body/macro_calls") else {
        return Ok(None);
    };

    let track_status = calls
        .pointer("/matcher.track.get/message/header/status_code")
        .and_then(|v| v.as_i64())
        .unwrap_or(200);
    if track_status != 200 {
        return Ok(None);
    }

    let track = calls.pointer("/matcher.track.get/message/body/track");
    let track_name = track
        .and_then(|t| t.get("track_name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let artist_name = track
        .and_then(|t| t.get("artist_name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let duration = track
        .and_then(|t| t.get("track_length"))
        .and_then(|v| v.as_f64())
        .filter(|&d| d > 0.0);

    // Musixmatch's fuzzy matcher often returns a different artist's song with the same title.
    // Require both title and artist (and duration when known) to match.
    let (Some(found_title), Some(found_artist)) = (track_name.as_deref(), artist_name.as_deref())
    else {
        return Ok(None);
    };
    let Some((name_rank, _)) = match_track(
        (target_title, target_artist, target_duration),
        (found_title, found_artist, duration.unwrap_or(0.0)),
    ) else {
        return Ok(None);
    };
    if name_rank != 0 {
        return Ok(None);
    }

    let sub_status = calls
        .pointer("/track.subtitles.get/message/header/status_code")
        .and_then(|v| v.as_i64())
        .unwrap_or(200);
    let synced = if sub_status == 200 {
        calls
            .pointer("/track.subtitles.get/message/body/subtitle_list/0/subtitle/subtitle_body")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    } else {
        None
    };

    let lyrics_obj = calls.pointer("/track.lyrics.get/message/body/lyrics");
    let restricted = lyrics_obj
        .and_then(|l| l.get("restricted"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        != 0;
    let instrumental = lyrics_obj
        .and_then(|l| l.get("instrumental"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        != 0;
    let plain = if !restricted {
        lyrics_obj
            .and_then(|l| l.get("lyrics_body"))
            .and_then(|v| v.as_str())
            .map(strip_mxm_disclaimer)
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    if synced.is_none() && plain.is_none() && !instrumental {
        return Ok(None);
    }

    Ok(Some(LyricsRecord {
        track_name,
        artist_name,
        duration,
        instrumental,
        synced_lyrics: synced,
        plain_lyrics: plain,
        source: LyricsSource::Musixmatch,
        ..Default::default()
    }))
}

impl LyricsProviderPort for MusixmatchLyricsAdapter {
    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        _album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        let token = self.get_token()?;
        let (title, artist) = search_query_parts(track_name, artist_name);

        let mut req = self
            .agent
            .get(MACRO_URL)
            .set("Cookie", "x-mxm-token-guid=")
            .query("format", "json")
            .query("namespace", "lyrics_richsynched")
            .query("subtitle_format", "lrc")
            .query("app_id", APP_ID)
            .query("q_track", title)
            .query("q_artist", artist)
            .query("usertoken", &token);

        if let Some(dur) = duration_sec.filter(|&d| d > 0.0) {
            req = req
                .query("f_subtitle_length", &format!("{}", dur.round() as u64))
                .query("f_subtitle_length_max_deviation", "3");
        }

        let val: Value = req
            .call()
            .map_err(|e| format!("Musixmatch lyrics fetch failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Musixmatch lyrics JSON decode failed: {e}"))?;

        match parse_macro_response(&val, track_name, artist_name, duration_sec) {
            Ok(Some(rec)) => Ok(vec![rec]),
            Ok(None) => Ok(Vec::new()),
            Err(e) => {
                if e.contains("401") {
                    self.clear_token();
                }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_musixmatch_token_and_macro_subtitles() {
        let ok_tok = json!({
            "message": {
                "header": { "status_code": 200 },
                "body": { "user_token": "abc123token" }
            }
        });
        assert_eq!(parse_token_response(&ok_tok).unwrap(), "abc123token");

        let blocked_tok = json!({
            "message": {
                "header": { "status_code": 200 },
                "body": { "user_token": "UpgradeOnlyUpgradeOnlyUpgradeOnlyUpgradeOnly" }
            }
        });
        assert!(parse_token_response(&blocked_tok).is_err());

        let macro_json = json!({
            "message": {
                "header": { "status_code": 200 },
                "body": {
                    "macro_calls": {
                        "matcher.track.get": {
                            "message": {
                                "body": {
                                    "track": {
                                        "track_name": "Hello",
                                        "artist_name": "Adele",
                                        "track_length": 295
                                    }
                                }
                            }
                        },
                        "track.subtitles.get": {
                            "message": {
                                "body": {
                                    "subtitle_list": [{
                                        "subtitle": {
                                            "subtitle_body": "[00:06.10] Hello, it's me"
                                        }
                                    }]
                                }
                            }
                        }
                    }
                }
            }
        });
        let rec = parse_macro_response(&macro_json, "Hello", "Adele", Some(295.0))
            .unwrap()
            .unwrap();
        assert_eq!(rec.source, LyricsSource::Musixmatch);
        assert_eq!(rec.track_name.as_deref(), Some("Hello"));
        assert_eq!(rec.artist_name.as_deref(), Some("Adele"));
        assert_eq!(rec.duration, Some(295.0));
        assert_eq!(rec.synced_lyrics.as_deref(), Some("[00:06.10] Hello, it's me"));

        // Rejects a mismatched artist returned by Musixmatch's fuzzy matcher.
        assert!(parse_macro_response(&macro_json, "Hello", "Different Artist", Some(295.0))
            .unwrap()
            .is_none());
    }
}
