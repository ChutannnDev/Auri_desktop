//! Lyric timing lab: on-demand checks against real provider data. Every test here is ignored;
//! run one with `cargo test lyric_lab -- --ignored --nocapture` and `AURI_LAB_DIR` set to a
//! folder for the fixtures.
//!
//! - `fetch_fixtures` saves what each provider returns for the songs in `SONGS`.
//! - `diagnose` shows which source the app picks for each song, and how it is timed.
//! - `estimator_accuracy` removes real word timing, estimates it again from line timing alone
//!   and reports how far each word start lands from the real one (`AURI_LAB_SHOW=<title>`
//!   prints it line by line).
//! - `line_source_lead` compares the line stamps of line-timed sources with real word timing.
//! - `show_estimate` prints the estimate for `AURI_LAB_ONLY` between `AURI_LAB_FROM` and
//!   `AURI_LAB_TO` seconds.

use crate::domain::lrc::{estimate_word_timing, parse_lrc};
use crate::domain::matching::{drop_other_versions, rank_lyrics};
use crate::domain::{LyricLine, LyricsProviderPort, LyricsRecord, LyricsSource};
use serde_json::{json, Value};
use std::path::PathBuf;

/// `(title, artist, held out for testing)`. Held-out songs are never used to tune numbers.
const SONGS: &[(&str, &str, bool)] = &[
    // Reported songs.
    ("ICONIC HEART", "Hearts2Hearts", false),
    ("CHOOM", "BABYMONSTER", false),
    ("Strategy", "TWICE", false),
    ("Looks Can Kill", "IVE", false),
    ("BAD", "ATEEZ", false),
    // English.
    ("Blinding Lights", "The Weeknd", false),
    ("Someone Like You", "Adele", false),
    ("Lose Yourself", "Eminem", false),
    ("HUMBLE.", "Kendrick Lamar", true),
    ("Perfect", "Ed Sheeran", true),
    ("Espresso", "Sabrina Carpenter", false),
    ("Bohemian Rhapsody", "Queen", false),
    ("Cruel Summer", "Taylor Swift", false),
    ("Shape of You", "Ed Sheeran", false),
    ("Die With A Smile", "Lady Gaga", true),
    ("Billie Jean", "Michael Jackson", true),
    // Korean.
    ("Super Shy", "NewJeans", false),
    ("LOVE DIVE", "IVE", false),
    ("Through the Night", "IU", false),
    ("God's Menu", "Stray Kids", false),
    ("Spring Day", "BTS", true),
    ("Next Level", "aespa", true),
    ("Hype Boy", "NewJeans", false),
    ("Magnetic", "ILLIT", true),
    ("Ditto", "NewJeans", false),
    ("APT.", "ROSÉ", false),
    ("Dynamite", "BTS", false),
    ("Seven (feat. Latto)", "Jung Kook", true),
    // Japanese.
    ("アイドル", "YOASOBI", false),
    ("Lemon", "米津玄師", false),
    ("Pretender", "Official髭男dism", true),
    ("夜に駆ける", "YOASOBI", false),
    ("紅蓮華", "LiSA", false),
    ("First Love", "宇多田ヒカル", false),
    ("怪獣の花唄", "Vaundy", true),
    // Mandarin.
    ("晴天", "周杰伦", false),
    ("稻香", "周杰伦", false),
    ("光年之外", "G.E.M.邓紫棋", true),
    ("双截棍", "周杰伦", false),
    ("告白气球", "周杰伦", false),
    ("平凡之路", "朴树", false),
    ("演员", "薛之谦", true),
    // Spanish / Latin.
    ("Despacito", "Luis Fonsi", true),
];

fn lab_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("AURI_LAB_DIR").expect("set AURI_LAB_DIR"))
}

fn fixture_path(title: &str, artist: &str) -> PathBuf {
    let name: String = format!("{artist} - {title}")
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' })
        .collect();
    lab_dir().join(format!("{name}.json"))
}

fn source_name(source: LyricsSource) -> &'static str {
    source.label()
}

fn source_from(name: &str) -> LyricsSource {
    [
        LyricsSource::Amll,
        LyricsSource::Kugou,
        LyricsSource::Netease,
        LyricsSource::Lrclib,
        LyricsSource::Spotify,
    ]
    .into_iter()
    .find(|s| s.label() == name)
    .unwrap_or_default()
}

fn record_json(r: &LyricsRecord) -> Value {
    json!({
        "source": source_name(r.source),
        "track_name": r.track_name,
        "artist_name": r.artist_name,
        "duration": r.duration,
        "instrumental": r.instrumental,
        "plain": r.plain_lyrics,
        "synced": r.synced_lyrics,
        "ttml": r.ttml_lyrics,
        "word": r.word_lyrics,
        "word_romaji": r.word_romaji,
    })
}

fn record_from(v: &Value) -> LyricsRecord {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    LyricsRecord {
        track_name: s("track_name"),
        artist_name: s("artist_name"),
        duration: v.get("duration").and_then(Value::as_f64),
        instrumental: v.get("instrumental").and_then(Value::as_bool).unwrap_or(false),
        plain_lyrics: s("plain"),
        synced_lyrics: s("synced"),
        ttml_lyrics: s("ttml"),
        word_lyrics: s("word"),
        word_romaji: serde_json::from_value(v["word_romaji"].clone()).unwrap_or_default(),
        source: source_from(v.get("source").and_then(Value::as_str).unwrap_or("")),
    }
}

/// `(duration the app would see, records of every provider)`.
fn load_fixture(title: &str, artist: &str) -> Option<(Option<f64>, Vec<LyricsRecord>)> {
    let text = std::fs::read_to_string(fixture_path(title, artist)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let records = v["records"].as_array()?.iter().map(record_from).collect();
    Some((v["duration"].as_f64(), records))
}

#[test]
#[ignore]
fn fetch_fixtures() {
    use crate::infrastructure::amll_adapter::AmllTtmlAdapter;
    use crate::infrastructure::kugou_adapter::KugouLyricsAdapter;
    use crate::infrastructure::lrclib_adapter::LrclibAdapter;
    use crate::infrastructure::netease_adapter::NeteaseLyricsAdapter;

    std::fs::create_dir_all(lab_dir()).unwrap();
    let only = std::env::var("AURI_LAB_ONLY").ok();
    let lrclib = LrclibAdapter::new();
    let providers: Vec<Box<dyn LyricsProviderPort>> = vec![
        Box::new(AmllTtmlAdapter::new()),
        Box::new(KugouLyricsAdapter::new()),
        Box::new(NeteaseLyricsAdapter::new()),
    ];
    for &(title, artist, _) in SONGS {
        if only.as_deref().is_some_and(|o| !title.contains(o)) {
            continue;
        }
        if fixture_path(title, artist).exists() && only.is_none() {
            continue;
        }
        // The player reports a duration; LRCLIB's exact match carries Spotify's.
        let mut records = lrclib.fetch(title, artist, "", None).unwrap_or_default();
        let duration = std::env::var("AURI_LAB_DURATION")
            .ok()
            .and_then(|d| d.parse().ok())
            .or_else(|| records.iter().filter_map(|r| r.duration).find(|d| *d > 0.0));
        for p in &providers {
            match p.fetch(title, artist, "", duration) {
                Ok(found) => records.extend(found),
                Err(e) => eprintln!("{title}: {e}"),
            }
        }
        let out = json!({
            "title": title,
            "artist": artist,
            "duration": duration,
            "records": records.iter().map(record_json).collect::<Vec<_>>(),
        });
        std::fs::write(fixture_path(title, artist), serde_json::to_string_pretty(&out).unwrap())
            .unwrap();
        println!("{title}: {} records, duration {duration:?}", records.len());
    }
}

fn describe(rec: &LyricsRecord) -> &'static str {
    if rec.ttml_lyrics.is_some() {
        "ttml"
    } else if rec.word_lyrics.is_some() {
        "word"
    } else if rec.synced_lyrics.is_some() {
        "lrc"
    } else {
        "plain"
    }
}

fn timed_lines(lines: &[LyricLine]) -> usize {
    lines.iter().filter(|l| l.words.len() >= 2).count()
}

#[test]
#[ignore]
fn diagnose() {
    for &(title, artist, _) in SONGS.iter().take(5) {
        let Some((duration, records)) = load_fixture(title, artist) else {
            println!("{title}: no fixture");
            continue;
        };
        println!("=== {artist} - {title} (duration {duration:?})");
        for r in &records {
            println!(
                "  found {:8} {:5} {:?} dur {:?}",
                source_name(r.source),
                describe(r),
                r.track_name,
                r.duration
            );
        }
        let kept = drop_other_versions(title, records);
        let ranked = rank_lyrics(title, artist, kept, duration);
        for (i, (r, lines)) in ranked.iter().enumerate() {
            let first = lines.first().map_or(0, |l| l.start_ms);
            let last = lines.last().map_or(0, |l| l.end_ms);
            println!(
                "  {} {:8} {:5} {:?} lines {} word-split {} span {}..{} ms",
                if i == 0 { "PICK" } else { "    " },
                source_name(r.source),
                describe(r),
                r.track_name,
                lines.len(),
                timed_lines(lines),
                first,
                last
            );
        }
    }
}

/// Lines of `title` as a word-timed source has them, or `None` when no source times words.
fn truth_lines(records: Vec<LyricsRecord>, title: &str, artist: &str, duration: Option<f64>) -> Option<(LyricsSource, Vec<LyricLine>)> {
    let ranked = rank_lyrics(title, artist, drop_other_versions(title, records), duration);
    let (rec, lines) = ranked.into_iter().next()?;
    // Mostly word-split lines, as the ranking requires for real word timing.
    (timed_lines(&lines) * 10 > lines.len() * 6).then_some((rec.source, lines))
}

fn lrc_stamp(ms: i64) -> String {
    format!("[{:02}:{:02}.{:02}]", ms / 60_000, ms / 1000 % 60, ms % 1000 / 10)
}

/// UTF-16 offsets of the letters of `text` the lead sings: not spaces, brackets or anything
/// inside brackets.
fn lead_letters(text: &str) -> Vec<u32> {
    let (mut out, mut depth, mut unit) = (Vec::new(), 0usize, 0u32);
    for c in text.chars() {
        match c {
            '(' | '\u{FF08}' => depth += 1,
            ')' | '\u{FF09}' => depth = depth.saturating_sub(1),
            _ if c.is_whitespace() || depth > 0 => {}
            _ => out.push(unit),
        }
        unit += c.len_utf16() as u32;
    }
    out
}

/// Real start time of each lead letter of `line`; letters of one timed piece share its time
/// evenly. `None` for a letter no piece covers.
fn letter_times(line: &LyricLine) -> Vec<Option<i64>> {
    let letters = lead_letters(&line.text);
    letters
        .iter()
        .map(|&at| {
            let w = line
                .words
                .iter()
                .find(|w| at >= w.utf16_start && at < w.utf16_start + w.utf16_len)?;
            let inside: Vec<u32> = letters
                .iter()
                .copied()
                .filter(|u| *u >= w.utf16_start && *u < w.utf16_start + w.utf16_len)
                .collect();
            let index = inside.iter().position(|u| *u == at).unwrap_or(0) as i64;
            Some(w.start_ms + (w.end_ms - w.start_ms) * index / inside.len().max(1) as i64)
        })
        .collect()
}

#[derive(Default)]
struct Errors {
    signed: Vec<i64>,
}

impl Errors {
    fn row(&self, name: &str) -> String {
        let mut abs: Vec<i64> = self.signed.iter().map(|e| e.abs()).collect();
        abs.sort_unstable();
        let mut signed = self.signed.clone();
        signed.sort_unstable();
        let pct = |v: &[i64], p: usize| v.get((v.len().max(1) - 1) * p / 100).copied().unwrap_or(0);
        let within = abs.iter().filter(|e| **e <= 200).count() * 1000 / abs.len().max(1);
        format!(
            "{name:28} words {:5}  median {:4} ms  p90 {:5} ms  <=200ms {:3}.{}%  bias {:+5} ms",
            abs.len(),
            pct(&abs, 50),
            pct(&abs, 90),
            within / 10,
            within % 10,
            pct(&signed, 50)
        )
    }
}

/// Word start errors of the estimator on one song: real timing is turned into plain line
/// timing (as an LRC file has it), estimated again, then compared word by word.
fn estimate_errors(truth: &[LyricLine], show: bool) -> Errors {
    let lrc: String = truth
        .iter()
        .map(|l| format!("{}{}\n", lrc_stamp(l.start_ms), l.text))
        .collect();
    let mut estimated = parse_lrc(&lrc);
    estimate_word_timing(&mut estimated);
    let mut errors = Errors::default();
    for real in truth {
        let times = letter_times(real);
        let Some(est) = estimated
            .iter()
            .find(|e| (e.start_ms - real.start_ms).abs() <= 10 && lead_letters(&e.text).len() == times.len())
        else {
            continue;
        };
        let letters = lead_letters(&est.text);
        let mut shown = String::new();
        for w in &est.words {
            let first = letters
                .iter()
                .position(|u| *u >= w.utf16_start && *u < w.utf16_start + w.utf16_len);
            if let Some(real_ms) = first.and_then(|i| times[i]) {
                errors.signed.push(w.start_ms - real_ms);
                shown.push_str(&format!(" {}[{}{:+}]", w.text, real_ms - real.start_ms, w.start_ms - real_ms));
            }
        }
        if show {
            let next = truth.iter().find(|l| l.start_ms > real.start_ms).map_or(0, |l| l.start_ms);
            println!("{:7.2} gap {:5} sung {:5} |{shown}", real.start_ms as f64 / 1000.0, next - real.start_ms,
                real.words.last().map_or(0, |w| w.end_ms) - real.start_ms);
        }
    }
    errors
}

#[test]
#[ignore]
fn estimator_accuracy() {
    let (mut tune, mut test) = (Errors::default(), Errors::default());
    let show = std::env::var("AURI_LAB_SHOW").ok();
    for &(title, artist, held_out) in SONGS {
        let Some((duration, records)) = load_fixture(title, artist) else {
            continue;
        };
        let Some((source, truth)) = truth_lines(records, title, artist, duration) else {
            println!("{title:28} no word timing");
            continue;
        };
        let errors = estimate_errors(&truth, show.as_deref() == Some(title));
        println!("{}  [{}{}]", errors.row(title), source_name(source), if held_out { ", test" } else { "" });
        let all = if held_out { &mut test } else { &mut tune };
        all.signed.extend(errors.signed);
    }
    println!("{}", tune.row("TUNING SET"));
    println!("{}", test.row("TEST SET"));
}


fn line_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .take(6)
        .collect()
}

/// How far line-timed sources put each line from the first real word of word-timed sources.
#[test]
#[ignore]
fn line_source_lead() {
    let mut by_truth: std::collections::BTreeMap<&str, Vec<i64>> = Default::default();
    for &(title, artist, _) in SONGS {
        let Some((duration, records)) = load_fixture(title, artist) else {
            continue;
        };
        let ranked = rank_lyrics(title, artist, drop_other_versions(title, records.clone()), duration);
        for (truth_rec, truth) in ranked.iter().filter(|(_, l)| timed_lines(l) * 10 > l.len() * 6) {
            for rec in records.iter().filter(|r| r.word_lyrics.is_none() && r.ttml_lyrics.is_none()) {
                let Some(lrc) = rec.synced_lyrics.as_deref() else { continue };
                let mut deltas: Vec<i64> = parse_lrc(lrc)
                    .iter()
                    .filter_map(|l| {
                        let key = line_key(&l.text);
                        let real = truth
                            .iter()
                            .filter(|t| !key.is_empty() && line_key(&t.text) == key)
                            .filter_map(|t| t.words.first().map(|w| w.start_ms))
                            .min_by_key(|s| (s - l.start_ms).abs())?;
                        Some(l.start_ms - real).filter(|d| d.abs() < 1500)
                    })
                    .collect();
                if deltas.len() < 10 {
                    continue;
                }
                deltas.sort_unstable();
                let median = deltas[deltas.len() / 2];
                let mut abs: Vec<i64> = deltas.iter().map(|d| d.abs()).collect();
                abs.sort_unstable();
                let picked = if ranked.iter().any(|(r, _)| r.synced_lyrics.as_deref() == Some(lrc)) { "*" } else { " " };
                println!("{title:20} {:8}{picked} vs {:6}: lines {:3} median {median:+5} ms  |median| {:4} ms", source_name(rec.source), source_name(truth_rec.source), deltas.len(), abs[abs.len() / 2]);
                by_truth.entry(source_name(truth_rec.source)).or_default().push(median);
            }
        }
    }
    for (truth, mut medians) in by_truth {
        medians.sort_unstable();
        println!("vs {truth}: {} sources, median of medians {:+} ms, all {medians:?}", medians.len(), medians[medians.len() / 2]);
    }
}

/// Prints the estimated words of the picked source of `AURI_LAB_ONLY` between `AURI_LAB_FROM`
/// and `AURI_LAB_TO` (seconds).
#[test]
#[ignore]
fn show_estimate() {
    let only = std::env::var("AURI_LAB_ONLY").unwrap();
    let sec = |k: &str, d: i64| std::env::var(k).ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(d) * 1000;
    let (from, to) = (sec("AURI_LAB_FROM", 0), sec("AURI_LAB_TO", 999));
    for &(title, artist, _) in SONGS.iter().filter(|s| s.0.contains(only.as_str())) {
        let Some((duration, records)) = load_fixture(title, artist) else { continue };
        let ranked = rank_lyrics(title, artist, drop_other_versions(title, records), duration);
        let Some((pick, mut lines)) = ranked.into_iter().next() else { continue };
        estimate_word_timing(&mut lines);
        println!("{title}: {}", source_name(pick.source));
        for l in lines.iter().filter(|l| l.start_ms >= from && l.start_ms <= to) {
            let words: Vec<String> = l.words.iter().map(|w| format!("{}@{:.2}", w.text, w.start_ms as f64 / 1000.0)).collect();
            println!("{:7.2}-{:7.2} {}", l.start_ms as f64 / 1000.0, l.end_ms as f64 / 1000.0, words.join(" "));
        }
    }
}
