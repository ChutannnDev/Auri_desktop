use crate::domain::matching::{language_version, same_version};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const INDEX_URLS: [&str; 2] = [
    "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/metadata/raw-lyrics-index.jsonl",
    "https://cdn.jsdelivr.net/gh/amll-dev/amll-ttml-db@main/metadata/raw-lyrics-index.jsonl",
];
const RAW_BASES: [&str; 2] = [
    "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/raw-lyrics/",
    "https://cdn.jsdelivr.net/gh/amll-dev/amll-ttml-db@main/raw-lyrics/",
];
const INDEX_TTL_SECS: u64 = 24 * 60 * 60;

fn index_cache_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Auri")
            .join("amll-index.jsonl"),
    )
}

fn normalize_str(s: &str) -> String {
    let mut cleaned = s.to_lowercase();
    // Strip common trailing version tags like "(feat. ...)", "(Remastered)", "- Single Version"
    for sep in [" (feat.", " (ft.", " [feat.", " - remaster", " (remaster"] {
        if let Some(pos) = cleaned.find(sep) {
            cleaned.truncate(pos);
        }
    }
    cleaned
        .chars()
        .filter(|c| c.is_alphanumeric() || !c.is_ascii())
        .collect()
}

fn extract_index_entry(val: &Value) -> Option<(String, Vec<String>, Vec<String>)> {
    let raw_file = val.get("rawLyricFile")?.as_str()?.to_string();
    let mut titles = Vec::new();
    let mut artists = Vec::new();

    // Format A: {"metadata": [["musicName", ["Title"]], ["artists", ["Artist"]]], "rawLyricFile": "..."}
    if let Some(meta_arr) = val.get("metadata").and_then(|m| m.as_array()) {
        for pair in meta_arr {
            if let Some(items) = pair.as_array() {
                if items.len() >= 2 {
                    let key = items[0].as_str().unwrap_or("");
                    if let Some(vals) = items[1].as_array() {
                        for v in vals {
                            if let Some(s) = v.as_str() {
                                if key == "musicName" {
                                    titles.push(s.to_string());
                                } else if key == "artists" {
                                    artists.push(s.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Format B: flat {"musicName": "...", "artists": ["..."]}
    if titles.is_empty() {
        if let Some(t) = val.get("musicName").and_then(|v| v.as_str()) {
            titles.push(t.to_string());
        }
    }
    if artists.is_empty() {
        if let Some(arr) = val.get("artists").and_then(|v| v.as_array()) {
            for v in arr {
                if let Some(s) = v.as_str() {
                    artists.push(s.to_string());
                }
            }
        } else if let Some(s) = val.get("artists").and_then(|v| v.as_str()) {
            artists.push(s.to_string());
        }
    }

    if titles.is_empty() {
        None
    } else {
        Some((raw_file, titles, artists))
    }
}

fn split_artists(s: &str) -> Vec<String> {
    s.split([',', '&', '、', '/', '×'])
        .map(normalize_str)
        .filter(|a| !a.is_empty())
        .collect()
}

fn score_entry(
    target_title_norm: &str,
    target_artists: &[String],
    titles: &[String],
    artists: &[String],
) -> i32 {
    if target_title_norm.is_empty() {
        return 0;
    }

    let mut title_score = 0;
    for t in titles {
        let nt = normalize_str(t);
        if nt.is_empty() {
            continue;
        }
        if nt == target_title_norm {
            title_score = title_score.max(100);
        } else if nt.len() >= 4
            && target_title_norm.len() >= 4
            && (nt.contains(target_title_norm) || target_title_norm.contains(&nt))
        {
            title_score = title_score.max(70);
        }
    }
    if title_score == 0 {
        return 0;
    }

    if target_artists.is_empty() {
        return title_score;
    }

    let entry_artists: Vec<String> = artists.iter().flat_map(|a| split_artists(a)).collect();
    let artist_match = entry_artists.iter().any(|ea| {
        target_artists
            .iter()
            .any(|ta| ea == ta || ta.contains(ea) || ea.contains(ta))
    });

    if artist_match {
        title_score + 50
    } else {
        0
    }
}

pub fn find_best_ttml_in_reader<R: BufRead>(
    reader: R,
    track_name: &str,
    artist_name: &str,
) -> Option<String> {
    let target_title = normalize_str(track_name);
    let target_artists = split_artists(artist_name);
    if target_title.is_empty() {
        return None;
    }

    let mut best_score = 0;
    let mut best_file: Option<String> = None;

    for line in reader.lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some((file, titles, artists)) = extract_index_entry(&val) else {
            continue;
        };
        // An entry lists its titles in several languages; any of them can name the release.
        let marked = titles.iter().find(|t| language_version(t).is_some());
        if !same_version(track_name, marked.map_or("", String::as_str)) {
            continue;
        }
        let sc = score_entry(&target_title, &target_artists, &titles, &artists);
        if sc > 0 && sc >= best_score {
            best_score = sc;
            best_file = Some(file);
        }
    }

    best_file
}

pub struct AmllTtmlAdapter {
    agent: ureq::Agent,
}

impl AmllTtmlAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(45))
            .user_agent("Spotybuds/0.2.0 (https://github.com/spotybuds)")
            .build();
        Self { agent }
    }

    fn ensure_index_cached(&self) -> Result<PathBuf, String> {
        let path = index_cache_path().ok_or_else(|| "No APPDATA directory".to_string())?;
        let is_fresh = fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age.as_secs() < INDEX_TTL_SECS);

        if is_fresh {
            return Ok(path);
        }

        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        let mut last_err = String::new();
        for url in INDEX_URLS {
            match self.agent.get(url).call() {
                Ok(resp) => {
                    let tmp = path.with_extension("jsonl.tmp");
                    let mut out = File::create(&tmp)
                        .map_err(|e| format!("Failed creating temp index: {e}"))?;
                    let mut reader = resp.into_reader();
                    std::io::copy(&mut reader, &mut out)
                        .map_err(|e| format!("Failed writing AMLL index: {e}"))?;
                    let _ = fs::rename(&tmp, &path);
                    return Ok(path);
                }
                Err(e) => {
                    last_err = format!("AMLL index fetch failed ({url}): {e}");
                }
            }
        }

        // If network refresh failed but a stale cached file exists, still use it
        if path.exists() {
            Ok(path)
        } else {
            Err(last_err)
        }
    }

    fn fetch_raw_ttml(&self, raw_file: &str) -> Result<String, String> {
        let mut last_err = String::new();
        for base in RAW_BASES {
            let url = format!("{base}{raw_file}");
            match self.agent.get(&url).call() {
                Ok(resp) => {
                    return resp
                        .into_string()
                        .map_err(|e| format!("Failed reading AMLL TTML body: {e}"));
                }
                Err(e) => {
                    last_err = format!("AMLL TTML fetch failed ({url}): {e}");
                }
            }
        }
        Err(last_err)
    }

    pub fn try_fetch_ttml(
        &self,
        track_name: &str,
        artist_name: &str,
    ) -> Result<Option<String>, String> {
        let index_path = self.ensure_index_cached()?;
        let file = File::open(&index_path).map_err(|e| format!("Open AMLL index failed: {e}"))?;
        let reader = BufReader::new(file);

        let Some(raw_file) = find_best_ttml_in_reader(reader, track_name, artist_name) else {
            return Ok(None);
        };

        let xml = self.fetch_raw_ttml(&raw_file)?;
        if xml.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(xml))
        }
    }
}

impl LyricsProviderPort for AmllTtmlAdapter {
    fn warmup(&self) {
        let _ = self.ensure_index_cached();
    }

    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        _album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        Ok(self
            .try_fetch_ttml(track_name, artist_name)?
            .map(|ttml| LyricsRecord {
                duration: duration_sec,
                ttml_lyrics: Some(ttml),
                source: LyricsSource::Amll,
                ..Default::default()
            })
            .into_iter()
            .collect())
    }
}

/// Asks every provider at once and returns all their candidates.
pub struct CompositeLyricsAdapter {
    providers: Vec<Box<dyn LyricsProviderPort>>,
}

impl CompositeLyricsAdapter {
    pub fn new(providers: Vec<Box<dyn LyricsProviderPort>>) -> Self {
        Self { providers }
    }
}

impl LyricsProviderPort for CompositeLyricsAdapter {
    fn warmup(&self) {
        for provider in &self.providers {
            provider.warmup();
        }
    }

    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        let outcomes: Vec<Result<Vec<LyricsRecord>, String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = self
                .providers
                .iter()
                .map(|p| {
                    scope.spawn(move || p.fetch(track_name, artist_name, album_name, duration_sec))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("lyrics provider panicked".into())))
                .collect()
        });

        let mut records = Vec::new();
        let mut last_err = None;
        for outcome in outcomes {
            match outcome {
                Ok(list) => records.extend(list),
                Err(e) => last_err = Some(e),
            }
        }
        match last_err {
            Some(e) if records.is_empty() => Err(e),
            _ => Ok(records),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn matches_amll_jsonl_index_and_prefers_latest() {
        let jsonl = concat!(
            r#"{"metadata":[["musicName",["Idol"]],["artists",["YOASOBI"]]],"rawLyricFile":"old.ttml"}"#,
            "\n",
            r#"{"metadata":[["musicName",["Idol"]],["artists",["YOASOBI"]]],"rawLyricFile":"newer.ttml"}"#,
            "\n",
            r#"{"musicName":"Night Dancer","artists":["imase"],"rawLyricFile":"night.ttml"}"#,
            "\n"
        );

        let hit1 = find_best_ttml_in_reader(Cursor::new(jsonl), "Idol (feat. Test)", "YOASOBI");
        assert_eq!(hit1.as_deref(), Some("newer.ttml"));

        let hit2 = find_best_ttml_in_reader(Cursor::new(jsonl), "Night Dancer", "imase");
        assert_eq!(hit2.as_deref(), Some("night.ttml"));

        let miss = find_best_ttml_in_reader(Cursor::new(jsonl), "Unknown Song", "Nobody");
        assert_eq!(miss, None);
    }
}
