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
    for marker in [
        " (feat.",
        " (ft.",
        " [feat.",
        " [ft.",
        " - remaster",
        " (remaster",
        " - from \"",
        " - from '",
        " - from ",
        " (from \"",
        " (from '",
        " (from ",
        " [from \"",
        " [from ",
    ] {
        if let Some(pos) = lower.find(marker) {
            return title[..pos].trim();
        }
    }
    title.trim()
}

fn primary_artist(artist: &str) -> &str {
    artist.split([',', '、', '&']).next().unwrap_or("").trim()
}

/// Video/upload tags that are not part of a song title.
const TITLE_NOISE: [&str; 44] = [
    "official", "video", "audio", "lyric", "lyrics", "visualizer", "mv", "m/v", "pv", "hd", "hq",
    "4k", "uhd", "1080p", "720p", "60fps", "explicit", "clean", "live", "performance", "clip",
    "stage", "fancam", "session", "sessions", "color", "coded", "karaoke", "320kbps", "kbps",
    "mp3", "flac", "special", "practice", "dance", "relay", "band", "acoustic", "studio", "choom",
    "직캠", "가사", "公式", "歌詞",
];
const AUDIO_EXTENSIONS: [&str; 9] =
    [".mp3", ".flac", ".m4a", ".wav", ".ogg", ".opus", ".aac", ".wma", ".alac"];

/// Known YouTube show/broadcast/sub tags inside brackets that are never part of a song title.
const NOISE_PHRASES: [&str; 14] = [
    "the first take", "it's live", "its live", "studio choom", "music bank", "inkigayo",
    "m countdown", "music core", "killing voice", "tiny desk", "color coded", "eng sub",
    "han/rom/eng", "kan/rom/eng",
];

/// True when a bracketed part like `(Official Music Video)`, `[Live Clip]`, or `[THE FIRST TAKE]`
/// only describes the upload.
fn is_noise_group(inner: &str) -> bool {
    let lower = inner.trim().to_ascii_lowercase();
    if NOISE_PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let words: Vec<String> = inner
        .split(|c: char| c.is_whitespace() || c == '-' || c == '|' || c == '/' || c == '·')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let has_noise = words.iter().any(|w| TITLE_NOISE.contains(&w.as_str()));
    let all_allowed = words.iter().all(|w| {
        TITLE_NOISE.contains(&w.as_str())
            || [
                "music", "the", "with", "version", "ver", "ver.", "full", "remastered",
                "remaster", "eng", "sub", "subs", "rom", "han", "kan", "cc", "track", "mood",
                "sampler", "teaser", "shorts", "short", "edit", "mix",
            ]
            .contains(&w.as_str())
    });
    !words.is_empty() && has_noise && all_allowed
}

fn strip_trailing_mv_tags(title: &str) -> String {
    let mut t = title.trim();
    // Strip browser tab suffix ` - YouTube`.
    if t.to_ascii_lowercase().ends_with(" - youtube") {
        t = t[..t.len() - " - youtube".len()].trim();
    }
    // Drop trailing ` | ...`, ` // ...`, ` • ...` upload/show tags (loop for multiple segments).
    loop {
        let split = t
            .rsplit_once(" | ")
            .or_else(|| t.rsplit_once(" // "))
            .or_else(|| t.rsplit_once(" • "));
        let Some((left, right)) = split else {
            break;
        };
        let r = right.to_ascii_lowercase();
        let right_is_noise = is_noise_group(right)
            || [
                "official", "mv", "m/v", "pv", "live", "clip", "performance", "stage", "lyrics",
                "audio", "video", "first take", "it's live", "its live", "studio choom", "colors",
                "kbs", "mnet", "sbs", "mbc", "1thek", "music bank", "inkigayo", "countdown",
                "4k", "hd", "sub", "fancam", "practice", "session", "tiny desk", "vevo",
            ]
            .iter()
            .any(|k| r.contains(k));
        if right_is_noise && !left.trim().is_empty() {
            t = left.trim();
        } else {
            break;
        }
    }
    // Strip trailing unbracketed upload suffixes like `Official MV`, `Live MV`, `M/V`, `MV`.
    loop {
        let lower = t.to_ascii_lowercase();
        let mut stripped = None;
        for suffix in [
            " official music video",
            " official live video",
            " official live performance",
            " official performance video",
            " official lyric video",
            " official video",
            " official audio",
            " official m/v",
            " official mv",
            " special clip",
            " performance video",
            " music video",
            " lyric video",
            " live performance",
            " live video",
            " live clip",
            " live mv",
            " m/v",
            " mv",
            " pv",
        ] {
            if lower.ends_with(suffix) && t.len() > suffix.len() {
                stripped = Some(t[..t.len() - suffix.len()].trim());
                break;
            }
        }
        match stripped {
            Some(next) if !next.is_empty() => t = next,
            _ => break,
        }
    }
    t.trim_matches(|c: char| matches!(c, '|' | '/' | '~' | '★' | '♪' | '♫' | '🎵' | '🎶' | '✨'))
        .trim()
        .to_string()
}

fn is_publisher_channel(artist: &str) -> bool {
    let lower = artist.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    [
        "smtown", "hybe", "bighit", "jyp", "yg entertainment", "starship", "1thek", "stone music",
        "genie music", "kakao", "cube", "rbw", "wakeone", "pledis", "source music", "ador",
        "belift", "the first take", "it's live", "its live", "studio choom", "kbs", "mnet", "sbs",
        "mbc", "colors", "tiny desk", "npr music", "bbc radio", "vevo", "avex", "sony music",
        "universal music", "warner music", "atlantic", "monstercat", "ncs", "trap nation",
        "entertainment", "records", "labels", "music", "channel", "unknown artist", "unknown",
        "various artists", "youtube",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn strip_alt_script_parens(artist: &str) -> String {
    let trimmed = artist.trim();
    if let Some((before, rest)) = trimmed.split_once('(') {
        if rest.ends_with(')') && !before.trim().is_empty() {
            return before.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn extract_quoted_title(title: &str) -> Option<(String, String)> {
    for (open, close) in [
        ('"', '"'),
        ('\'', '\''),
        ('‘', '’'),
        ('「', '」'),
        ('『', '』'),
        ('《', '》'),
    ] {
        let Some(start) = title.find(open) else {
            continue;
        };
        let open_len = open.len_utf8();
        let rest = &title[start + open_len..];
        let Some(rel_end) = rest.find(close) else {
            continue;
        };
        let left = title[..start].trim();
        let quoted = rest[..rel_end].trim();
        if !left.is_empty() && !quoted.is_empty() {
            let clean_artist = strip_alt_script_parens(left);
            if !clean_artist.is_empty() {
                return Some((clean_artist, quoted.to_string()));
            }
        }
    }
    None
}

fn strip_noise_groups(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[', '【']) {
        let close_char = match rest[open..].chars().next() {
            Some('(') => ')',
            Some('[') => ']',
            _ => '】',
        };
        let open_len = rest[open..].chars().next().map_or(1, char::len_utf8);
        let Some(close) = rest[open + open_len..].find(close_char) else {
            break;
        };
        let inner = &rest[open + open_len..open + open_len + close];
        let end = open + open_len + close + close_char.len_utf8();
        out.push_str(&rest[..open]);
        if !is_noise_group(inner) {
            out.push_str(&rest[open..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `ArtistVEVO`, `Artist - Topic` and `Artist Official` are channel names, not artists.
fn clean_channel_artist(artist: &str) -> String {
    let mut a = artist.trim();
    for suffix in [" - Topic", "VEVO", " Official", " official"] {
        if let Some(stripped) = a.strip_suffix(suffix) {
            a = stripped.trim();
        }
    }
    a.to_string()
}

/// Cleans what browsers and local players report: upload tags in the title, channel names as
/// artist, `Artist - Song` titles, and file names like `01 - Artist - Song.mp3`.
pub fn clean_media_metadata(title: &str, artist: &str) -> (String, String) {
    let mut title = title.trim().to_string();
    let lower = title.to_ascii_lowercase();
    if let Some(ext) = AUDIO_EXTENSIONS.iter().find(|e| lower.ends_with(*e)) {
        title.truncate(title.len() - ext.len());
        // Leading track number: `01 - `, `01. `, `1 `.
        let digits = title.chars().take_while(char::is_ascii_digit).count();
        if (1..=3).contains(&digits) {
            let after = title[digits..].trim_start_matches([' ', '.', '-', '_']);
            if !after.is_empty() {
                title = after.to_string();
            }
        }
        title = title.replace('_', " ");
    }
    let mut title = strip_trailing_mv_tags(&strip_noise_groups(&title));
    let mut artist = clean_channel_artist(artist);
    if matches!(
        artist.to_ascii_lowercase().as_str(),
        "unknown artist" | "unknown" | "various artists" | "youtube"
    ) {
        artist.clear();
    }

    if let Some((left, right)) = title
        .split_once(" - ")
        .or_else(|| title.split_once(" – "))
        .or_else(|| title.split_once(" — "))
        .or_else(|| title.split_once(" / "))
    {
        let (left, right) = (strip_alt_script_parens(left), right.trim().to_string());
        let right_is_number = !right.is_empty() && right.chars().all(|c| c.is_ascii_digit());
        if !left.is_empty() && !right.is_empty() && !right_is_number {
            if artist.is_empty() || is_publisher_channel(&artist) {
                artist = left;
                title = right;
            } else if names_match(&left, &artist) {
                if left.len() < artist.len() {
                    artist = left;
                }
                title = right;
            }
        }
    } else if artist.is_empty() || is_publisher_channel(&artist) {
        if let Some((parsed_artist, parsed_title)) = extract_quoted_title(&title) {
            artist = parsed_artist;
            title = parsed_title;
        }
    }
    // Re-strip any trailing MV tag revealed after splitting `Artist - Song MV`.
    title = strip_trailing_mv_tags(&strip_noise_groups(&title));
    (title, artist)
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

/// Words that name another take of a song: a cover (an AI one too) or an edit. Many keep the
/// name, and covers sung over the original backing track keep its length, but none keep its
/// vocal timing.
const EDIT_MARKERS: [&[&str]; 13] = [
    &["ai"],
    &["cover"],
    &["sped", "up"],
    &["speed", "up"],
    &["slowed"],
    &["nightcore"],
    &["remix"],
    &["live"],
    &["acoustic"],
    &["instrumental"],
    &["inst"],
    &["off", "vocal"],
    &["karaoke"],
];

/// The edits a title names, as indexes into `EDIT_MARKERS`. Only bracketed parts and what
/// follows ` - ` describe an edit: `Live Forever` is a song, `Song (Live)` is an edit of one.
/// Credits like `(feat. AI)` name artists, not edits.
fn edits(title: &str) -> Vec<usize> {
    let lower = title.to_lowercase();
    let mut notes: Vec<String> = Vec::new();
    let mut depth = 0usize;
    for c in lower.chars() {
        match c {
            '(' | '[' | '\u{FF08}' | '\u{3010}' => {
                depth += 1;
                notes.push(String::new());
            }
            ')' | ']' | '\u{FF09}' | '\u{3011}' => depth = depth.saturating_sub(1),
            _ if depth > 0 => notes.last_mut().into_iter().for_each(|n| n.push(c)),
            _ => {}
        }
    }
    for dash in [" - ", " \u{2013} "] {
        if let Some((_, after)) = lower.split_once(dash) {
            notes.push(after.to_string());
        }
    }
    let mut found = Vec::new();
    for note in &notes {
        let words: Vec<&str> = note
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        if words.first().is_some_and(|w| ["feat", "ft", "featuring", "with", "prod"].contains(w)) {
            continue;
        }
        found.extend(
            (0..EDIT_MARKERS.len())
                .filter(|&i| words.windows(EDIT_MARKERS[i].len()).any(|w| w == EDIT_MARKERS[i])),
        );
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// True when the track title explicitly names an instrumental / off-vocal / karaoke edit.
pub fn is_instrumental_title(title: &str) -> bool {
    edits(title).into_iter().any(|idx| {
        matches!(
            EDIT_MARKERS.get(idx).copied(),
            Some(&["instrumental"] | &["inst"] | &["off", "vocal"] | &["karaoke"])
        )
    })
}

/// A language release shares its name and length with the original, but not its words; a cover
/// or an edit shares the words, but not their timing.
pub fn same_version(a: &str, b: &str) -> bool {
    language_version(a) == language_version(b) && edits(a) == edits(b)
}

/// The script the lyrics are mostly written in.
pub fn sung_language(rec: &LyricsRecord) -> Option<SongLanguage> {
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
    let want_instrumental = is_instrumental_title(title);
    records.retain(|r| {
        if want_instrumental && !r.instrumental {
            // An instrumental track must not inherit unnamed vocal lyrics from the main track.
            return r
                .track_name
                .as_deref()
                .is_some_and(|name| same_version(title, name));
        }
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
    let (diff, rank_ms) = match target.2 {
        Some(t) if found.2 > 0.0 => {
            let d = (t - found.2).abs();
            (d, (d * 1000.0) as i64)
        }
        // Unknown duration is allowed, but ranks behind candidates whose duration actually matched.
        Some(_) => (0.0, (TRACK_TOLERANCE_SEC * 1000.0) as i64 + 1),
        None => (0.0, 0),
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
    Some((rank, rank_ms))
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

/// Shifts a line and all of its word/romanized/backing timestamps by `delta_ms`.
fn shift_line(line: &mut LyricLine, delta_ms: i64) {
    line.start_ms = (line.start_ms + delta_ms).max(0);
    if line.end_ms > 0 {
        line.end_ms = (line.end_ms + delta_ms).max(line.start_ms);
    }
    for w in &mut line.words {
        w.start_ms = (w.start_ms + delta_ms).max(0);
        w.end_ms = (w.end_ms + delta_ms).max(w.start_ms);
    }
    for w in &mut line.romanized_words {
        w.start_ms = (w.start_ms + delta_ms).max(0);
        w.end_ms = (w.end_ms + delta_ms).max(w.start_ms);
    }
    if let Some(bg) = line.background.as_deref_mut() {
        shift_line(bg, delta_ms);
    }
}

/// Aligns `lines` (including word/syllable timings) to a trusted `reference` (e.g. Spotify's
/// own synced lyrics) by applying the median timestamp offset across matched lines.
/// Returns the shift applied in milliseconds, or `0` if no consistent offset was found.
pub fn align_lyrics_to_reference(lines: &mut [LyricLine], reference: &[LyricLine]) -> i64 {
    const MAX_SHIFT_MS: i64 = 15_000;
    const MIN_SHIFT_MS: i64 = 40;
    const CONSISTENCY_MS: i64 = 1_500;

    let src = line_keys(lines);
    let ref_keys = line_keys(reference);
    if src.len() < 3 || ref_keys.len() < 3 {
        return 0;
    }

    let mut deltas = Vec::new();
    for (key, src_start) in &src {
        let nearest = ref_keys
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, ref_start)| ref_start - src_start)
            .min_by_key(|d| d.abs());
        if let Some(delta) = nearest {
            if delta.abs() <= MAX_SHIFT_MS {
                deltas.push(delta);
            }
        }
    }

    if deltas.len() < 3 {
        return 0;
    }
    deltas.sort_unstable();
    let median = deltas[deltas.len() / 2];

    let consistent = deltas
        .iter()
        .filter(|&&d| (d - median).abs() <= CONSISTENCY_MS)
        .count();
    if consistent * 2 <= deltas.len() || median.abs() < MIN_SHIFT_MS {
        return 0;
    }

    for line in lines.iter_mut() {
        shift_line(line, median);
    }
    median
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
    let Some((in_full, in_other)) = shared else {
        return false;
    };
    if in_full >= in_other + INTRO_EXTRA_LINES {
        return true;
    }
    // Even 1–2 extra opening lines count as a skipped intro when they start well before `other`.
    in_full > in_other
        && full
            .first()
            .zip(other.first())
            .is_some_and(|((_, f_start), (_, o_start))| f_start + 1500 <= *o_start)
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

/// No full song is this short: lyrics for a recording this long are for a preview clip, which
/// a player that reports no duration would otherwise accept.
const SNIPPET_MAX_SEC: f64 = 30.0;

/// The best candidate of each source, most trusted first: the right title, then timing (real
/// word timing that other sources do not contradict), then the
/// word splitting that sweeps best.
pub fn rank_lyrics(
    title: &str,
    artist: &str,
    records: Vec<LyricsRecord>,
    target_duration: Option<f64>,
) -> Vec<(LyricsRecord, Vec<LyricLine>)> {
    let candidates: Vec<Candidate> = records
        .into_iter()
        .filter(|r| match (target_duration, r.duration) {
            (Some(target), Some(dur)) if dur > 0.0 => (target - dur).abs() <= 4.0,
            (None, Some(dur)) if dur > 0.0 => dur >= SNIPPET_MAX_SEC,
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
        // Another artist's upload of the title is a cover unless another source confirms it.
        let credited = support[i] > 0
            || c.record.artist_name.as_deref().is_none_or(|name| names_match(primary_artist(artist), name));
        let (split_lines, piece_quality) = word_detail(&c.lines);
        // Mostly whole-line stamps are line timing, whatever the format says.
        let word_timed = split_lines > 5;
        // Best fraction (0..=10) of lines confirmed in both text and timing by another source.
        let lyric_accuracy = candidates
            .iter()
            .enumerate()
            .filter(|&(j, other)| j != i && other.record.source != c.record.source)
            .map(|(_, other)| {
                let (shared, within) = compare(&c.keys, &other.keys, AGREE_MS);
                if has_enough_shared(&c.keys, shared) && within * 2 >= shared {
                    within * 10 / c.keys.len().max(1)
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0);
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
            lyric_accuracy,
            credited,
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
        rank_lyrics("Song", "Artist", records, target_duration).into_iter().next()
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

        // When Kugou returns both Korean and Japanese KRCs under the plain title (like ICONIC
        // HEART), Japanese wins when more sources have Japanese, and ties still go to Korean.
        let iconic_heart = vec![
            record(LyricsSource::Kugou, Some("ICONIC HEART"), "밤"),
            record(LyricsSource::Kugou, Some("ICONIC HEART"), "あ"),
            record(LyricsSource::Lrclib, Some("ICONIC HEART"), "あ"),
            record(LyricsSource::Netease, Some("ICONIC HEART"), "あ"),
        ];
        let kept = drop_other_versions("ICONIC HEART", iconic_heart.clone());
        assert_eq!(kept.len(), 3);
        assert!(kept.iter().all(|r| sung_language(r) == Some(SongLanguage::Ja)));
        assert!(kept.iter().any(|r| r.source == LyricsSource::Kugou));

        let tie = vec![
            record(LyricsSource::Kugou, Some("ICONIC HEART"), "밤"),
            record(LyricsSource::Kugou, Some("ICONIC HEART"), "あ"),
        ];
        let kept_tie = drop_other_versions("ICONIC HEART", tie);
        assert_eq!(kept_tie.len(), 1);
        assert_eq!(sung_language(&kept_tie[0]), Some(SongLanguage::Ko));

        let kept_kr_ver = drop_other_versions(
            "ICONIC HEART (Korean Ver.)",
            vec![
                record(LyricsSource::Kugou, Some("ICONIC HEART (Korean Ver.)"), "밤"),
                record(LyricsSource::Lrclib, Some("ICONIC HEART (Korean Ver.)"), "밤"),
            ],
        );
        assert_eq!(kept_kr_ver.len(), 2);

        let target = ("RUDE!", "Hearts2Hearts", None);
        assert!(match_track(target, ("RUDE! (Japanese Ver.)", "Hearts2Hearts", 0.0)).is_none());

        // A candidate whose duration matches ranks ahead of one with no duration reported.
        let with_dur = match_track(("ICONIC HEART", "Hearts2Hearts", Some(190.0)), ("ICONIC HEART", "Hearts2Hearts", 189.0)).unwrap();
        let no_dur = match_track(("ICONIC HEART", "Hearts2Hearts", Some(190.0)), ("ICONIC HEART", "Hearts2Hearts", 0.0)).unwrap();
        assert!(with_dur < no_dur);
    }

    #[test]
    fn rejects_covers_and_edits_the_player_is_not_playing() {
        for other in [
            "ICONIC HEART\u{FF08}AI\u{FF09}",
            "ICONIC HEART (Cover Hearts2Hearts)",
            "ICONIC HEART (Sped Up)",
            "ICONIC HEART - Slowed + Reverb",
            "ICONIC HEART (Speed Up Ver.)",
            "ICONIC HEART [Instrumental]",
            "ICONIC HEART (Live at Tokyo Dome)",
            "ICONIC HEART (Inverness Remix)",
        ] {
            assert!(!same_version("ICONIC HEART", other), "{other}");
            assert!(same_version(other, other), "{other}");
        }
        // Words in the name itself, and credits, are not edits.
        assert!(same_version("Live Forever", "Live Forever"));
        assert!(same_version("Song (feat. AI)", "Song"));
        assert!(same_version("Cover Me", "Cover Me (feat. Someone)"));
        assert!(match_track(("Looks Can Kill", "IVE", None), ("Looks Can Kill (Sped Up)", "IVE", 0.0)).is_none());

        let named = |name: &str| LyricsRecord {
            track_name: Some(name.into()),
            ..lrc(LyricsSource::Netease, 0)
        };
        let kept = drop_other_versions("Song", vec![named("Song\u{FF08}AI\u{FF09}"), named("Song")]);
        assert_eq!(kept.len(), 1);

        // Soundtrack origin tag `- From "K - On !!"` strips cleanly for search & matching,
        // while `- Instrumental` drops unnamed vocal lyrics from the main track.
        assert_eq!(
            search_query_parts(r#"Utauyo !! Miracle - From "K - On !!""#, "Ho - Kago Tea Time").0,
            "Utauyo !! Miracle"
        );
        assert!(is_instrumental_title("Utauyo !! Miracle - Instrumental"));
        assert!(!is_instrumental_title(r#"Utauyo !! Miracle - From "K - On !!""#));
        let inst_kept = drop_other_versions(
            "Utauyo !! Miracle - Instrumental",
            vec![lrc(LyricsSource::Netease, 0)],
        );
        assert!(inst_kept.is_empty());
        assert_eq!(kept[0].track_name.as_deref(), Some("Song"));
    }

    #[test]
    fn drops_preview_clips_when_the_player_reports_no_length() {
        let clip = LyricsRecord {
            duration: Some(19.0),
            ..yrc(LyricsSource::Kugou, 0)
        };
        let full = lrc(LyricsSource::Lrclib, 0);
        let (rec, _) = pick_best_lyrics(vec![clip, full], None).unwrap();
        assert_eq!(rec.source, LyricsSource::Lrclib);
    }

    #[test]
    fn prefers_the_artists_own_lyrics_over_an_unconfirmed_upload_by_someone_else() {
        let by = |artist: &str, source, shift| LyricsRecord {
            artist_name: Some(artist.into()),
            ..lrc(source, shift)
        };
        // Neither is confirmed by the other: the upload credited to someone else loses.
        let records = vec![by("Uploader", LyricsSource::Netease, 5), by("Artist", LyricsSource::Lrclib, 0)];
        let (rec, _) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::Lrclib);
        // Confirmed by another source, a differently written artist name still counts.
        let records = vec![by("Uploader", LyricsSource::Netease, 0), by("Artist", LyricsSource::Lrclib, 0)];
        let (rec, _) = pick_best_lyrics(records, Some(200.0)).unwrap();
        assert_eq!(rec.source, LyricsSource::Netease);
    }

    #[test]
    fn cleans_youtube_and_file_metadata() {
        let c = |t: &str, a: &str| clean_media_metadata(t, a);
        assert_eq!(c("Pony - Ginuwine (Official Music Video) [4K]", "GinuwineVEVO").0, "Pony - Ginuwine");
        assert_eq!(c("Ginuwine - Pony (Official Video)", "GinuwineVEVO"), ("Pony".into(), "Ginuwine".into()));
        assert_eq!(c("Pony", "Ginuwine - Topic"), ("Pony".into(), "Ginuwine".into()));
        assert_eq!(c("01 - Ginuwine - Pony.mp3", ""), ("Pony".into(), "Ginuwine".into()));
        assert_eq!(c("Song (Live at Wembley)", "A"), ("Song (Live at Wembley)".into(), "A".into()));
        assert_eq!(c("Song (feat. B) [Lyrics]", "A").0, "Song (feat. B)");
        assert_eq!(c("Blink - 182", "Band").0, "Blink - 182");
        assert_eq!(
            c("Hearts2Hearts 'RUDE!' MV", "SMTOWN"),
            ("RUDE!".into(), "Hearts2Hearts".into())
        );
        assert_eq!(
            c("IU - Love wins all | Live Clip", "이지금 [IU Official]"),
            ("Love wins all".into(), "IU".into())
        );
        assert_eq!(
            c("01 - Artist - Song [320kbps].mp3", "Unknown Artist"),
            ("Song".into(), "Artist".into())
        );
        assert_eq!(
            c("[MV] IVE (아이브) - LOVE DIVE | THE FIRST TAKE | 4K - YouTube", "STARSHIP"),
            ("LOVE DIVE".into(), "IVE".into())
        );
        assert_eq!(
            c("YOASOBI / アイドル (Official Music Video)", "Ayase / YOASOBI"),
            ("アイドル".into(), "YOASOBI".into())
        );
        assert_eq!(
            c("[it's Live] NewJeans (뉴진스) - Ditto (Band Live Ver.)", "it's Live"),
            ("Ditto".into(), "NewJeans".into())
        );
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

        // Even 1–2 intro lines that start well before Spotify's first line count.
        let one_line_intro = parse_lrc("[00:03.00]intro hook\n[00:12.00]verse one");
        let spotify_dots = parse_lrc("[00:00.00]\n[00:12.00]verse one");
        assert!(has_missing_intro(&one_line_intro, &spotify_dots));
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

    #[test]
    fn aligns_word_synced_lyrics_to_spotify_reference_timing() {
        let mut online = parse_word_lyrics(
            "[10000,3000](10000,1000,0)Hello (11000,2000,0)world\n\
             [15000,3000](15000,1500,0)Second (16500,1500,0)line\n\
             [20000,3000](20000,1000,0)Third (21000,2000,0)line",
            &[],
        );
        // Spotify's master starts 1200ms later than the online provider.
        let spotify = parse_lrc(
            "[00:11.20]Hello world\n\
             [00:16.20]Second line\n\
             [00:21.20]Third line",
        );

        let shift = align_lyrics_to_reference(&mut online, &spotify);
        assert_eq!(shift, 1200);
        assert_eq!(online[0].start_ms, 11_200);
        assert_eq!(online[0].words[0].start_ms, 11_200);
        assert_eq!(online[0].words[0].end_ms, 12_200);
        assert_eq!(online[0].words[1].start_ms, 12_200);
        assert_eq!(online[2].start_ms, 21_200);
    }

    #[test]
    fn does_not_align_when_songs_do_not_match() {
        let mut online = parse_lrc(
            "[00:10.00]Completely different\n\
             [00:15.00]Lyrics here\n\
             [00:20.00]Nothing matches",
        );
        let spotify = parse_lrc(
            "[00:12.00]Hello world\n\
             [00:17.00]Second line\n\
             [00:22.00]Third line",
        );

        assert_eq!(align_lyrics_to_reference(&mut online, &spotify), 0);
        assert_eq!(online[0].start_ms, 10_000);
    }
}
