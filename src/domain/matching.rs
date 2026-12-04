//! Deciding which provider result belongs to the playing track and which timing to trust.

use super::lrc::{parse_lrc, parse_word_lyrics};
use super::ttml::parse_ttml;
use super::{LyricLine, LyricsRecord, LyricsSource, SongLanguage};
use std::cmp::Reverse;

/// Max duration difference for a provider's song to count as the same recording.
const TRACK_TOLERANCE_SEC: f64 = 3.0;
/// Two sources agree on a line when their start times are this close.
const AGREE_MS: i64 = 700;
/// Looser, to tell word-timed lyrics from Spotify's: its hand-set line stamps often lead the
/// vocal by a second, while a wrong edit is off by several.
const SAME_RECORDING_MS: i64 = 1500;
/// Characters of a line compared across sources (they split and annotate lines differently).
const LINE_KEY_CHARS: usize = 6;

fn strip_feat_suffix(title: &str) -> &str {
    let lower = title.to_ascii_lowercase();
    for marker in [" (feat.", " (ft.", " [feat.", " [ft.", " - remaster", " (remaster"] {
        if let Some(pos) = lower.find(marker) {
            return title[..pos].trim();
        }
    }
    title.trim()
}

fn primary_artist(artist: &str) -> &str {
    artist.split([',', '、', '&']).next().unwrap_or("").trim()
}

/// `(title, artist)` with featured-artist noise removed.
pub fn search_query_parts<'a>(title: &'a str, artist: &'a str) -> (&'a str, &'a str) {
    (strip_feat_suffix(title), primary_artist(artist))
}

pub fn search_query(title: &str, artist: &str) -> String {
    let (title, artist) = search_query_parts(title, artist);
    format!("{artist} {title}").trim().to_string()
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn names_match(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// Spellings (normalized) that mark a release sung in another language.
const VERSION_MARKERS: [(SongLanguage, &[&str]); 3] = [
    (
        SongLanguage::Ja,
        &["japaneseve", "japanver", "jpnver", "jpver", "日本語", "日文版", "日语版", "일본어"],
    ),
    (
        SongLanguage::Ko,
        &["koreanve", "koreaver", "krver", "韩语版", "韓語版", "韩文版", "韓国語", "한국어"],
    ),
    (
        SongLanguage::Zh,
        &[
            "chineseve", "chinaver", "mandarinve", "cantoneseve", "cnver", "中文版", "国语版",
            "國語版", "粤语版", "중국어",
        ],
    ),
];
/// Fewer characters than this of a script is a stray word, not the language of the lyrics.
const LANGUAGE_MIN_CHARS: usize = 20;

/// The language release a title names, if any.
pub fn language_version(title: &str) -> Option<SongLanguage> {
    let title = normalize(title);
    VERSION_MARKERS
        .iter()
        .find(|(_, markers)| markers.iter().any(|m| title.contains(m)))
        .map(|(language, _)| *language)
}

/// A language release shares its name and length with the original, but not its words.
pub fn same_version(a: &str, b: &str) -> bool {
    language_version(a) == language_version(b)
}

/// The script the lyrics are mostly written in.
fn sung_language(rec: &LyricsRecord) -> Option<SongLanguage> {
    let (mut hangul, mut kana, mut han) = (0, 0, 0);
    for line in parse_record(rec) {
        for c in line.text.chars() {
            match c as u32 {
                0xAC00..=0xD7AF => hangul += 1,
                0x3040..=0x30FF => kana += 1,
                0x4E00..=0x9FFF => han += 1,
                _ => {}
            }
        }
    }
    if hangul >= LANGUAGE_MIN_CHARS && hangul > kana {
        Some(SongLanguage::Ko)
    } else if kana >= LANGUAGE_MIN_CHARS && kana > hangul {
        Some(SongLanguage::Ja)
    } else if han >= LANGUAGE_MIN_CHARS && hangul == 0 && kana == 0 {
        Some(SongLanguage::Zh)
    } else {
        None
    }
}

/// Removes lyrics for another release of the track. A source can mislabel a language release,
/// so the script of the words is checked too.
pub fn drop_other_versions(title: &str, mut records: Vec<LyricsRecord>) -> Vec<LyricsRecord> {
    records.retain(|r| {
        r.track_name
            .as_deref()
            .is_none_or(|name| same_version(title, name))
    });
    let languages: Vec<_> = records.iter().map(sung_language).collect();
    // Only an upload under exactly this title has a say: "Song (AI)" is a cover.
    let wanted_name = normalize(strip_feat_suffix(title));
    let exact: Vec<bool> = records
        .iter()
        .map(|r| {
            r.track_name
                .as_deref()
                .is_none_or(|name| normalize(strip_feat_suffix(name)) == wanted_name)
        })
        .collect();
    let sources = |language| {
        let mut found: Vec<LyricsSource> = records
            .iter()
            .zip(&languages)
            .zip(&exact)
            .filter(|((_, l), exact)| **exact && **l == Some(language))
            .map(|(pair, _)| pair)
            .map(|(r, _)| r.source)
            .collect();
        found.sort();
        found.dedup();
        found.len()
    };
    let (ko, ja, zh) = (
        sources(SongLanguage::Ko),
        sources(SongLanguage::Ja),
        sources(SongLanguage::Zh),
    );
    let wanted = language_version(title);
    let wrong = |language: SongLanguage| match wanted {
        // The title says which language; only enforce it when some source has it.
        Some(wanted) => language != wanted && sources(wanted) > 0,
        // An original: Korean and Japanese go by majority and Korean wins a tie. Chinese words
        // are often translations and lose to a Korean or Japanese majority.
        None => match language {
            SongLanguage::Ja => ko > 0 && ko >= ja,
            SongLanguage::Ko => ja > ko,
            SongLanguage::Zh => ko.max(ja) > zh,
            _ => false,
        },
    };
    let keep: Vec<bool> = languages.iter().map(|l| !l.is_some_and(wrong)).collect();
    let mut keep = keep.into_iter();
    records.retain(|_| keep.next().unwrap_or(true));
    records
}

/// Lower is better: how well the names match, then how far the duration is off (ms).
pub type MatchRank = (u8, i64);

/// Compares `(title, artists, duration)` of the playing track and a provider's song.
pub fn match_track(
    target: (&str, &str, Option<f64>),
    found: (&str, &str, f64),
) -> Option<MatchRank> {
    let diff = match target.2 {
        Some(t) if found.2 > 0.0 => (t - found.2).abs(),
        _ => 0.0,
    };
    if diff > TRACK_TOLERANCE_SEC || !same_version(target.0, found.0) {
        return None;
    }
    let title = names_match(strip_feat_suffix(target.0), strip_feat_suffix(found.0));
    let artist = names_match(primary_artist(target.1), found.1);
    let rank = match (title, artist) {
        (true, true) => 0,
        (true, false) => 1,
        // Titles are often translated on Chinese services, so artist + duration still counts.
        (false, true) => 2,
        (false, false) => return None,
    };
    Some((rank, (diff * 1000.0) as i64))
}

fn is_credit(line: &LyricLine) -> bool {
    let t = line.text.trim().to_lowercase();
    t.contains('：')
        || t.contains(" : ")
        || ["lyrics by", "composed by", "produced by", "written by", "arranged by"]
            .iter()
            .any(|p| t.starts_with(p))
        // Kugou opens with "Title - Artist".
        || (line.start_ms < 1000 && t.contains(" - "))
}

fn parse_record(rec: &LyricsRecord) -> Vec<LyricLine> {
    let mut lines = rec
        .ttml_lyrics
        .as_deref()
        .map(parse_ttml)
        .filter(|v| !v.is_empty())
        .or_else(|| {
            rec.word_lyrics
                .as_deref()
                .map(|w| parse_word_lyrics(w, &rec.word_romaji))
                .filter(|v| !v.is_empty())
        })
        .or_else(|| rec.synced_lyrics.as_deref().map(parse_lrc))
        .unwrap_or_default();
    // Songwriter credits are not lyrics.
    let credits = lines.iter().take_while(|l| is_credit(l)).count();
    lines.drain(..credits);
    lines
}

struct Candidate {
    record: LyricsRecord,
    lines: Vec<LyricLine>,
    keys: Vec<(String, i64)>,
}

fn line_keys(lines: &[LyricLine]) -> Vec<(String, i64)> {
    lines
        .iter()
        .map(|l| {
            let key: String = normalize(&l.text).chars().take(LINE_KEY_CHARS).collect();
            (key, l.start_ms)
        })
        .filter(|(key, _)| !key.is_empty())
        .collect()
}

/// `(lines found in both, of those how many start at the same time)`.
fn compare(a: &[(String, i64)], b: &[(String, i64)], within_ms: i64) -> (usize, usize) {
    let mut shared = 0;
    let mut close = 0;
    for (key, start) in a {
        let nearest = b
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, s)| (s - start).abs())
            .min();
        if let Some(delta) = nearest {
            shared += 1;
            close += usize::from(delta <= within_ms);
        }
    }
    (shared, close)
}

fn has_enough_shared(a: &[(String, i64)], shared: usize) -> bool {
    shared > 0 && shared >= a.len().min(3)
}

fn agrees(a: &[(String, i64)], b: &[(String, i64)], within_ms: i64) -> bool {
    let (shared, close) = compare(a, b, within_ms);
    has_enough_shared(a, shared) && close * 2 > shared
}

/// Whether two sets of lyrics put the same lines at the same time.
pub fn same_timing(a: &[LyricLine], b: &[LyricLine]) -> bool {
    agrees(&line_keys(a), &line_keys(b), SAME_RECORDING_MS)
}

/// More opening lines than this missing is a skipped intro, not a different line split.
const INTRO_EXTRA_LINES: usize = 3;

/// Whether `full` has an opening that `other` skips, going by the first line both share.
pub fn has_missing_intro(full: &[LyricLine], other: &[LyricLine]) -> bool {
    let (full, other) = (line_keys(full), line_keys(other));
    let shared = full.iter().enumerate().find_map(|(i, (key, start))| {
        let at = other
            .iter()
            .position(|(k, s)| k == key && (s - start).abs() <= SAME_RECORDING_MS)?;
        Some((i, at))
    });
    shared.is_some_and(|(in_full, in_other)| in_full >= in_other + INTRO_EXTRA_LINES)
}

/// Fake/templated LRCs use hand-rounded stamps (xx.00/xx.50); real ones have 10ms resolution.
fn is_templated(c: &Candidate) -> bool {
    c.lines.len() >= 4
        && c.lines.iter().all(|l| l.words.is_empty())
        && c.lines.iter().take(12).all(|l| l.start_ms % 500 == 0)
}

/// A line this short can be one timed segment and still sweep like karaoke.
const SHORT_LINE_CHARS: usize = 6;

/// Whether one timed piece is a comfortable size to sweep: neither letter by letter nor a
/// whole phrase. A CJK, kana or hangul character is already a syllable.
fn is_karaoke_sized(piece: &str) -> bool {
    let length = piece.chars().filter(|c| c.is_alphanumeric()).count();
    let syllabic = piece
        .chars()
        .any(|c| matches!(c as u32, 0x3040..=0x30FF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF));
    if syllabic {
        (1..=4).contains(&length)
    } else {
        (2..=8).contains(&length)
    }
}

/// `(tenths of lines split into timed words, tenths of characters in karaoke-sized pieces)`.
fn word_detail(lines: &[LyricLine]) -> (usize, usize) {
    let (mut split, mut comfortable, mut chars) = (0, 0, 0);
    for line in lines {
        let length = line.text.chars().filter(|c| !c.is_whitespace()).count();
        let timed = line.words.iter().filter(|w| w.end_ms > w.start_ms);
        let mut pieces = 0;
        for word in timed {
            pieces += 1;
            if is_karaoke_sized(&word.text) {
                comfortable += word.text.chars().filter(|c| !c.is_whitespace()).count();
            }
        }
        split += usize::from(pieces >= 2 || (pieces == 1 && length <= SHORT_LINE_CHARS));
        chars += length;
    }
    (
        split * 10 / lines.len().max(1),
        comfortable * 10 / chars.max(1),
    )
}

/// The best candidate of each source, most trusted first: the right title, then timing (real
/// word timing that other sources do not contradict), then the
/// word splitting that sweeps best.
pub fn rank_lyrics(
    title: &str,
    records: Vec<LyricsRecord>,
    target_duration: Option<f64>,
) -> Vec<(LyricsRecord, Vec<LyricLine>)> {
    let candidates: Vec<Candidate> = records
        .into_iter()
        .filter(|r| match (target_duration, r.duration) {
            (Some(target), Some(dur)) if dur > 0.0 => (target - dur).abs() <= 4.0,
            _ => true,
        })
        .map(|record| {
            let lines = parse_record(&record);
            let keys = line_keys(&lines);
            Candidate { record, lines, keys }
        })
        .collect();

    // How many *other services* confirm each candidate's timing.
    let support: Vec<usize> = candidates
        .iter()
        .map(|a| {
            let mut sources: Vec<LyricsSource> = candidates
                .iter()
                .filter(|b| b.record.source != a.record.source && agrees(&a.keys, &b.keys, AGREE_MS))
                .map(|b| b.record.source)
                .collect();
            sources.sort();
            sources.dedup();
            sources.len()
        })
        .collect();

    let score = |i: usize| {
        let c = &candidates[i];
        let contradicted = support[i] == 0
            && candidates.iter().enumerate().any(|(j, other)| {
                other.record.source != c.record.source
                    && support[j] > 0
                    && has_enough_shared(&c.keys, compare(&c.keys, &other.keys, AGREE_MS).0)
            });
        // Chinese services translate titles, so agreement with another source also counts.
        let right_title = support[i] > 0
            || c.record.track_name.as_deref().is_none_or(|name| {
                names_match(strip_feat_suffix(title), strip_feat_suffix(name))
            });
        let (split_lines, piece_quality) = word_detail(&c.lines);
        // Mostly whole-line stamps are line timing, whatever the format says.
        let word_timed = split_lines > 5;
        let duration_off = match (target_duration, c.record.duration) {
            (Some(t), Some(d)) => ((t - d).abs() * 1000.0) as i64,
            _ => 0,
        };
        (
            !c.lines.is_empty(),
            c.record.instrumental,
            right_title,
            !contradicted,
            word_timed,
            !is_templated(c),
            support[i],
            piece_quality,
            Reverse(c.record.source),
            Reverse(duration_off),
        )
    };

    let mut order: Vec<usize> = (0..candidates.len())
        .filter(|&i| !candidates[i].lines.is_empty() || candidates[i].record.has_usable_content())
        .collect();
    order.sort_by_key(|&i| Reverse(score(i)));

    let mut candidates: Vec<Option<Candidate>> = candidates.into_iter().map(Some).collect();
    let mut ranked: Vec<(LyricsRecord, Vec<LyricLine>)> = Vec::new();
    for i in order {
        let Some(c) = candidates[i].take() else {
            continue;
        };
        if ranked.iter().all(|(r, _)| r.source != c.record.source) {
            ranked.push((c.record, c.lines));
        }
    }
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick_best_lyrics(
        records: Vec<LyricsRecord>,
        target_duration: Option<f64>,
    ) -> Option<(LyricsRecord, Vec<LyricLine>)> {
        rank_lyrics("Song", records, target_duration).into_iter().next()
    }

    fn lrc(source: LyricsSource, shift_sec: u32) -> LyricsRecord {
        let text: String = ["alpha one", "bravo two", "charlie three", "delta four"]
            .iter()
            .enumerate()
            .map(|(i, t)| format!("[00:{:02}.12]{t}\n", 10 + shift_sec + 3 * i as u32))
            .collect();
        LyricsRecord {
            duration: Some(200.0),
            synced_lyrics: Some(text),
            source,
            ..Default::default()
        }
    }

    fn yrc(source: LyricsSource, shift_sec: u32) -> LyricsRecord {
        let text: String = ["alpha one", "bravo two", "charlie three", "delta four"]
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let at = (10 + shift_sec + 3 * i as u32) * 1000 + 120;
                let (first, rest) = t.split_once(' ').unwrap();
                let next = at + 400;
                format!("[{at},900]({at},400,0){first} ({next},500,0){rest}\n")
            })
            .collect();
        LyricsRecord {
            duration: Some(200.0),
            word_lyrics: Some(text),
            source,
            ..Default::default()
        }
    }

    #[test]
    fn rejects_word_timing_that_other_sources_contradict() {
        let records = vec![
            yrc(LyricsSource::Netease, 5),
            lrc(LyricsSource::Netease, 0),
            lrc(LyricsSource::Lrclib, 0),
        ];
        let (rec, lines) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert!(rec.word_lyrics.is_none());
        assert_eq!(lines[0].start_ms, 10_120);
    }

    #[test]
    fn prefers_word_timing_that_is_confirmed_or_unchallenged() {
        let records = vec![lrc(LyricsSource::Lrclib, 6), yrc(LyricsSource::Kugou, 0)];
        let (rec, _) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::Kugou);

        let records = vec![
            yrc(LyricsSource::Netease, 5),
            yrc(LyricsSource::Kugou, 0),
            lrc(LyricsSource::Lrclib, 0),
        ];
        let (rec, _) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::Kugou);
    }

    #[test]
    fn prefers_title_then_real_word_splitting() {
        let named = |name: &str, record: LyricsRecord| LyricsRecord {
            track_name: Some(name.into()),
            ..record
        };
        // Word timing under another title loses to line timing under the right one.
        let records = vec![
            named("Other", yrc(LyricsSource::Kugou, 20)),
            named("Song", lrc(LyricsSource::Lrclib, 0)),
        ];
        let (rec, _) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::Lrclib);

        // One stamp per line is not word timing, whatever the source order says.
        let per_line = LyricsRecord {
            word_lyrics: Some(
                "[10120,900](10120,900,0)alpha one\n[13120,900](13120,900,0)bravo two".into(),
            ),
            source: LyricsSource::Amll,
            ..Default::default()
        };
        let records = vec![per_line, yrc(LyricsSource::Netease, 0)];
        let (rec, _) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::Netease);
    }

    #[test]
    fn prefers_word_sized_pieces_over_letters_or_phrases() {
        let timed = |source, pieces: &[&str]| {
            let body: String = pieces
                .iter()
                .enumerate()
                .map(|(i, p)| format!("({},100,0){p}", 1000 + 100 * i))
                .collect();
            LyricsRecord {
                word_lyrics: Some(format!("[1000,2000]{body}")),
                source,
                ..Default::default()
            }
        };
        let records = vec![
            timed(LyricsSource::Amll, &["s", "h", "i", "n", "e ", "b", "r", "i", "g", "h", "t"]),
            timed(LyricsSource::Kugou, &["shine bright ", "tonight"]),
            timed(LyricsSource::Netease, &["shine ", "bright ", "to", "night"]),
        ];
        let (rec, _) = pick_best_lyrics(records, None).unwrap();
        assert_eq!(rec.source, LyricsSource::Netease);
    }

    #[test]
    fn keeps_the_language_the_title_asks_for() {
        let record = |source, word: &str| LyricsRecord {
            source,
            synced_lyrics: Some(format!("[00:01.00]{}", word.repeat(LANGUAGE_MIN_CHARS))),
            ..Default::default()
        };
        let found = || {
            vec![
                record(LyricsSource::Kugou, "我"),
                record(LyricsSource::Netease, "밤"),
                record(LyricsSource::Lrclib, "밤"),
            ]
        };
        let kept = drop_other_versions("Song (Chinese Ver.)", found());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].source, LyricsSource::Kugou);
        // The original is Korean: the Chinese words are a translation.
        assert_eq!(drop_other_versions("Song", found()).len(), 2);
        assert!(!same_version("Song", "Song (Korean Ver.)"));
        assert!(!same_version("Song (中文版)", "Song (Japanese Version)"));
    }

    #[test]
    fn same_timing_allows_early_stamps_but_not_another_edit() {
        let lines = |shift| parse_record(&lrc(LyricsSource::Lrclib, shift));
        assert!(same_timing(&lines(0), &lines(1)));
        assert!(!same_timing(&lines(0), &lines(5)));
    }

    #[test]
    fn keeps_japanese_lyrics_only_for_the_japanese_version() {
        let record = |source, name: Option<&str>, word: &str| LyricsRecord {
            source,
            track_name: name.map(str::to_string),
            synced_lyrics: Some(format!("[00:01.00]{}", word.repeat(LANGUAGE_MIN_CHARS))),
            ..Default::default()
        };
        let found = || {
            vec![
                record(LyricsSource::Kugou, Some("RUDE! (Japanese Ver.)"), "あ"),
                // Japanese words under the original's name.
                record(LyricsSource::Netease, None, "あ"),
                record(LyricsSource::Lrclib, Some("RUDE!"), "밤"),
            ]
        };
        let kept = drop_other_versions("RUDE!", found());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].source, LyricsSource::Lrclib);

        let kept = drop_other_versions("RUDE! (Japanese Ver.)", found());
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|r| r.source != LyricsSource::Lrclib));

        // A Japanese original: one source with the Korean release's words under the plain
        // name is outvoted.
        let japanese_original = vec![
            record(LyricsSource::Kugou, Some("Song"), "밤"),
            // A cover under a decorated title has no say.
            record(LyricsSource::Netease, Some("Song (AI)"), "밤"),
            record(LyricsSource::Netease, Some("Song"), "あ"),
            record(LyricsSource::Lrclib, Some("Song"), "あ"),
        ];
        let kept = drop_other_versions("Song", japanese_original);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|r| r.source != LyricsSource::Kugou));

        // A song that only exists in Japanese keeps its lyrics.
        let only = vec![record(LyricsSource::Kugou, None, "あ")];
        assert_eq!(drop_other_versions("Song", only).len(), 1);

        let target = ("RUDE!", "Hearts2Hearts", None);
        assert!(match_track(target, ("RUDE! (Japanese Ver.)", "Hearts2Hearts", 0.0)).is_none());
    }

    #[test]
    fn notices_an_intro_that_one_source_skips() {
        let full = parse_lrc(
            "[00:01.00]one
[00:03.00]two
[00:05.00]three
[00:07.00]four
[00:17.00]verse",
        );
        let cut = parse_lrc("[00:06.00]yeah
[00:16.80]verse");
        assert!(has_missing_intro(&full, &cut));
        assert!(!has_missing_intro(&cut, &full));
        assert!(!has_missing_intro(&full, &full));
    }

    #[test]
    fn drops_wrong_duration_and_credit_lines() {
        let far = LyricsRecord {
            duration: Some(240.0),
            ..lrc(LyricsSource::Lrclib, 0)
        };
        assert!(pick_best_lyrics(vec![far], Some(200.0)).is_none());

        let credited = LyricsRecord {
            synced_lyrics: Some("[00:00.00]作词 : A\n[00:12.00]Real line".into()),
            ..Default::default()
        };
        let (_, lines) = pick_best_lyrics(vec![credited], None).unwrap();
        assert_eq!(lines[0].text, "Real line");
    }

    #[test]
    fn matches_translated_titles_but_not_other_recordings() {
        let target = ("midnaight moon (feat. 9Lana)", "Linmu, 9Lana", Some(168.0));
        assert!(match_track(target, ("月虹ミッドナイト", "Linmu, 9Lana", 167.9)).is_some());
        assert!(match_track(target, ("midnaight moon", "Linmu", 240.0)).is_none());
        assert!(match_track(target, ("Other", "Someone", 168.0)).is_none());
    }
}
