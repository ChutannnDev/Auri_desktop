use crate::domain::matching::search_query;
use crate::domain::{LyricsProviderPort, LyricsRecord};
use std::time::Duration;

pub struct LrclibAdapter {
    agent: ureq::Agent,
}

impl LrclibAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(8))
            .user_agent("Auri/0.2.0 (https://github.com/auri)")
            .build();
        Self { agent }
    }
}

impl LrclibAdapter {
    fn fetch_exact(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Option<LyricsRecord>, String> {
        let mut req = self
            .agent
            .get("https://lrclib.net/api/get")
            .query("track_name", track_name)
            .query("artist_name", artist_name);

        if !album_name.trim().is_empty() {
            req = req.query("album_name", album_name);
        }
        let dur_str;
        if let Some(dur) = duration_sec {
            if dur > 0.0 {
                dur_str = (dur.round() as i64).to_string();
                req = req.query("duration", &dur_str);
            }
        }

        match req.call() {
            Ok(resp) => resp
                .into_json::<LyricsRecord>()
                .map(Some)
                .map_err(|e| format!("LRCLIB get JSON parse failed: {e}")),
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(format!("LRCLIB get failed: {e}")),
        }
    }

    fn search(&self, query: &str) -> Result<Vec<LyricsRecord>, String> {
        match self
            .agent
            .get("https://lrclib.net/api/search")
            .query("q", query)
            .call()
        {
            Ok(resp) => resp
                .into_json::<Vec<LyricsRecord>>()
                .map_err(|e| format!("LRCLIB search JSON parse failed: {e}")),
            Err(ureq::Error::Status(404, _)) => Ok(Vec::new()),
            Err(e) => Err(format!("LRCLIB search failed: {e}")),
        }
    }
}

impl LyricsProviderPort for LrclibAdapter {
    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        let exact = self.fetch_exact(track_name, artist_name, album_name, duration_sec);
        if let Ok(Some(rec)) = &exact {
            // Only short-circuit when exact lookup returned actual synced lyrics
            // (not a potentially mis-tagged `instrumental: true` entry).
            if rec
                .synced_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                return Ok(vec![rec.clone()]);
            }
        }

        let mut found: Vec<LyricsRecord> = exact.clone().ok().flatten().into_iter().collect();
        match self.search(&search_query(track_name, artist_name)) {
            Ok(list) => found.extend(list),
            Err(e) if found.is_empty() => return Err(exact.err().unwrap_or(e)),
            Err(_) => {}
        }
        Ok(found)
    }
}
