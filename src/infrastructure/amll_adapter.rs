use crate::domain::matching::{language_version, same_version};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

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
    /// One index download at a time: warmup and a background fetch share the temp file.
    index_lock: Mutex<()>,
}

impl AmllTtmlAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(45))
            .user_agent("Spotybuds/0.2.0 (https://github.com/spotybuds)")
            .build();
        Self {
            agent,
            index_lock: Mutex::new(()),
        }
    }

    fn ensure_index_cached(&self) -> Result<PathBuf, String> {
        let path = index_cache_path().ok_or_else(|| "No APPDATA directory".to_string())?;
        // Held across the download; a waiter then finds the fresh file below.
        let _download = self.index_lock.lock().unwrap_or_else(|e| e.into_inner());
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

/// Max time a song waits when no synced lyrics have arrived yet.
const FETCH_DEADLINE: Duration = Duration::from_millis(3500);
/// Once any provider returns synced lyrics, wait at most this long for slower siblings
/// so cross-source ranking works without stalling on a slow/rate-limited provider.
const SETTLE_AFTER_HIT: Duration = Duration::from_millis(600);
/// Once 2+ synced providers arrive and one has word timing, settle almost immediately.
const SETTLE_AFTER_WORD_PAIR: Duration = Duration::from_millis(250);

struct Provider {
    port: Arc<dyn LyricsProviderPort>,
    /// Set while a fetch runs, so a slow provider never has more than one thread.
    busy: Arc<AtomicBool>,
}

/// Asks every provider at once and returns the candidates that arrive before the deadline.
/// A provider past the deadline keeps running in the background (the first AMLL index
/// download can take longer) and is skipped until it finishes.
pub struct CompositeLyricsAdapter {
    providers: Vec<Provider>,
    deadline: Duration,
}

impl CompositeLyricsAdapter {
    pub fn new(providers: Vec<Box<dyn LyricsProviderPort>>) -> Self {
        Self::with_deadline(providers, FETCH_DEADLINE)
    }

    fn with_deadline(providers: Vec<Box<dyn LyricsProviderPort>>, deadline: Duration) -> Self {
        let providers = providers
            .into_iter()
            .map(|p| Provider {
                port: Arc::from(p),
                busy: Arc::new(AtomicBool::new(false)),
            })
            .collect();
        Self {
            providers,
            deadline,
        }
    }
}

impl LyricsProviderPort for CompositeLyricsAdapter {
    fn warmup(&self) {
        for provider in &self.providers {
            provider.port.warmup();
        }
    }

    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        self.fetch_all(track_name, artist_name, album_name, duration_sec)
            .map(|(records, _)| records)
    }

    fn fetch_all(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<(Vec<LyricsRecord>, bool), String> {
        let (tx, rx) = mpsc::channel();
        let mut complete = true;
        let mut asked = 0;
        for (index, provider) in self.providers.iter().enumerate() {
            if provider.busy.swap(true, Ordering::AcqRel) {
                complete = false; // still busy with an earlier song
                continue;
            }
            let port = Arc::clone(&provider.port);
            let busy = Arc::clone(&provider.busy);
            let tx = tx.clone();
            let (title, artist, album) =
                (track_name.to_owned(), artist_name.to_owned(), album_name.to_owned());
            let spawned = std::thread::Builder::new().spawn(move || {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    port.fetch(&title, &artist, &album, duration_sec)
                }))
                .unwrap_or_else(|_| Err("lyrics provider panicked".into()));
                busy.store(false, Ordering::Release);
                let _ = tx.send((index, outcome));
            });
            if spawned.is_ok() {
                asked += 1;
            } else {
                provider.busy.store(false, Ordering::Release);
                complete = false;
            }
        }
        drop(tx);

        let mut end = Instant::now() + self.deadline;
        let mut arrived = Vec::with_capacity(asked);
        let mut last_err = None;
        let mut synced_providers = 0usize;
        let mut has_word_timed = false;
        for _ in 0..asked {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok((index, Ok(list))) => {
                    let got_synced = list.iter().any(LyricsRecord::has_synced_content);
                    if got_synced {
                        synced_providers += 1;
                        if list.iter().any(|r| {
                            r.ttml_lyrics
                                .as_deref()
                                .is_some_and(|s| !s.trim().is_empty())
                                || r.word_lyrics
                                    .as_deref()
                                    .is_some_and(|s| !s.trim().is_empty())
                        }) {
                            has_word_timed = true;
                        }
                        let grace = if synced_providers >= 2 && has_word_timed {
                            SETTLE_AFTER_WORD_PAIR
                        } else {
                            SETTLE_AFTER_HIT
                        };
                        let fast_end = Instant::now() + grace;
                        if fast_end < end {
                            end = fast_end;
                        }
                    }
                    arrived.push((index, list));
                }
                Ok((_, Err(e))) => {
                    complete = false;
                    last_err = Some(e);
                }
                Err(_) => {
                    complete = false;
                    last_err.get_or_insert_with(|| "lyrics providers timed out".into());
                    break;
                }
            }
        }
        // Provider order, as before, whatever order they answered in.
        arrived.sort_by_key(|(index, _)| *index);
        let records: Vec<LyricsRecord> = arrived.into_iter().flat_map(|(_, l)| l).collect();
        match last_err {
            Some(e) if records.is_empty() => Err(e),
            _ => Ok((records, complete)),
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

    struct Sleepy {
        delay: Duration,
        tag: &'static str,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl LyricsProviderPort for Sleepy {
        fn fetch(&self, _: &str, _: &str, _: &str, _: Option<f64>) -> Result<Vec<LyricsRecord>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.delay);
            Ok(vec![LyricsRecord {
                synced_lyrics: Some(self.tag.into()),
                ..Default::default()
            }])
        }
    }

    fn sleepy(ms: u64, tag: &'static str) -> (Box<dyn LyricsProviderPort>, Arc<std::sync::atomic::AtomicUsize>) {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p = Sleepy {
            delay: Duration::from_millis(ms),
            tag,
            calls: Arc::clone(&calls),
        };
        (Box::new(p), calls)
    }

    fn tags(records: &[LyricsRecord]) -> Vec<&str> {
        records.iter().filter_map(|r| r.synced_lyrics.as_deref()).collect()
    }

    #[test]
    fn composite_keeps_provider_order_when_all_answer_in_time() {
        let (slow, _) = sleepy(80, "first");
        let (fast, _) = sleepy(0, "second");
        let composite = CompositeLyricsAdapter::with_deadline(vec![slow, fast], Duration::from_secs(2));
        let (records, complete) = composite.fetch_all("t", "a", "al", None).unwrap();
        assert_eq!(tags(&records), ["first", "second"]);
        assert!(complete);
    }

    #[test]
    fn composite_stops_at_deadline_and_skips_a_provider_still_running() {
        let (slow, slow_calls) = sleepy(600, "slow");
        let (fast, _) = sleepy(0, "fast");
        let composite = CompositeLyricsAdapter::with_deadline(vec![slow, fast], Duration::from_millis(100));

        let started = Instant::now();
        let (records, complete) = composite.fetch_all("t", "a", "al", None).unwrap();
        assert!(started.elapsed() < Duration::from_millis(400));
        assert_eq!(tags(&records), ["fast"]);
        assert!(!complete);

        // The straggler is still running: no second thread for it.
        let (records, complete) = composite.fetch_all("t", "a", "al", None).unwrap();
        assert_eq!(tags(&records), ["fast"]);
        assert!(!complete);
        assert_eq!(slow_calls.load(Ordering::SeqCst), 1);

        // Once it finishes it is asked again.
        std::thread::sleep(Duration::from_millis(700));
        let composite_done = composite.fetch_all("t", "a", "al", None);
        assert_eq!(slow_calls.load(Ordering::SeqCst), 2);
        assert!(composite_done.is_ok());
    }

    #[test]
    fn composite_fails_when_nothing_arrives_in_time() {
        let (slow, _) = sleepy(300, "slow");
        let composite = CompositeLyricsAdapter::with_deadline(vec![slow], Duration::from_millis(50));
        assert!(composite.fetch_all("t", "a", "al", None).is_err());
    }
}
