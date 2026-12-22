use super::ttml::unescape_xml;
use super::{LyricLine, LyricWord, SongLanguage};

/// Silent stretch long enough to show interlude dots instead of a stale line.
pub const INTERLUDE_MIN_MS: i64 = 5000;

fn parse_mm_ss_frac(s: &str) -> Option<i64> {
    let mut parts = s.split(':');
    let min_str = parts.next()?;
    let rest = parts.next()?;
    // Some NetEase files write the fraction as `mm:ss:xx` instead of `mm:ss.xx`.
    let colon_frac = parts.next();
    if parts.next().is_some() {
        return None;
    }

    let min: i64 = min_str.parse().ok()?;
    let (sec_str, frac_str) = match rest.split_once('.') {
        Some((sec, frac)) => (sec, Some(frac)),
        None => (rest, colon_frac),
    };
    let sec: i64 = sec_str.parse().ok()?;
    let frac_ms: i64 = match frac_str {
        Some(f) if !f.is_empty() => {
            let digits: String = f.chars().take(3).collect();
            let val: i64 = digits.parse().ok()?;
            match digits.len() {
                1 => val * 100,
                2 => val * 10,
                _ => val,
            }
        }
        _ => 0,
    };
    Some((min * 60 + sec) * 1000 + frac_ms)
}

fn is_cjk_or_kana(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF
    )
}

fn strip_word_tags(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tag = String::new();
            let mut closed = false;
            for tc in chars.by_ref() {
                if tc == '>' {
                    closed = true;
                    break;
                }
                tag.push(tc);
            }
            if !closed || parse_mm_ss_frac(&tag).is_none() {
                out.push('<');
                out.push_str(&tag);
                if closed {
                    out.push('>');
                }
            }
        } else {
            out.push(c);
        }
    }
    unescape_xml(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn latin_word_syllable_tenths(word: &[u8]) -> i64 {
    let mut groups = 0i64;
    let mut in_vowels = false;
    for &b in word {
        let c = b.to_ascii_lowercase();
        let vowel = matches!(c, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
        if vowel && !in_vowels {
            groups += 1;
        }
        in_vowels = vowel;
    }
    if groups >= 2 {
        let n = word.len();
        let at = |i: usize| word[i].to_ascii_lowercase();
        let is_v = |b: u8| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
        // Silent trailing `-e` (`love`, `like`, `come`, `phone`, `where`), except syllabic `-le` (`table`).
        if at(n - 1) == b'e' && !is_v(at(n - 2)) && !(at(n - 2) == b'l' && n >= 3 && !is_v(at(n - 3))) {
            groups -= 1;
        } else if n >= 4 && at(n - 2) == b'e' && at(n - 1) == b'd' && !is_v(at(n - 3))
            && !matches!(at(n - 3), b't' | b'd' | b'l')
        {
            // `-ed` without an extra syllable (`loved`, `called`, `turned`, not `blinded` or `settled`).
            groups -= 1;
        } else if n >= 4 && at(n - 2) == b'e' && at(n - 1) == b's' && !is_v(at(n - 3))
            && !matches!(at(n - 3), b's' | b'z' | b'x' | b'c' | b'g' | b'l')
            && !(n >= 5 && matches!(at(n - 3), b'h') && matches!(at(n - 4), b's' | b'c'))
        {
            // `-es` without an extra syllable (`comes`, `likes`, `times`, not `places` or `wishes`).
            groups -= 1;
        }
    }
    groups * 10
}

/// Syllables sung for `text`, in tenths: a vowel group of Latin text, a kana mora, a hangul
/// block or a Chinese character each count one. Kanji in Japanese usually read as two morae
/// and sometimes one; 1.6 matched real word timing best.
fn syllable_tenths(text: &str, japanese: bool) -> i64 {
    let mut tenths = 0;
    let mut latin_word: Vec<u8> = Vec::new();
    let mut in_vowels = false;
    let flush_latin = |buf: &mut Vec<u8>, acc: &mut i64| {
        if !buf.is_empty() {
            *acc += latin_word_syllable_tenths(buf);
            buf.clear();
        }
    };
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            latin_word.push(c as u8);
            continue;
        }
        // Keep apostrophes inside contractions (`don't`, `you're`, `I've`) as one word.
        if matches!(c, '\'' | '\u{2019}') && !latin_word.is_empty() {
            continue;
        }
        flush_latin(&mut latin_word, &mut tenths);
        let vowel = matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
        tenths += match c as u32 {
            // Small kana and the long vowel mark extend the mora before them.
            0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049 | 0x3083 | 0x3085 | 0x3087 | 0x30A1
            | 0x30A3 | 0x30A5 | 0x30A7 | 0x30A9 | 0x30E3 | 0x30E5 | 0x30E7 | 0x30FC => 0,
            0x3040..=0x30FF | 0xAC00..=0xD7AF => 10,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF if japanese => 16,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF => 10,
            _ if c.is_ascii_digit() => 10,
            _ if c.is_alphabetic() && vowel && !in_vowels => 10,
            _ => 0,
        };
        in_vowels = vowel && c.is_alphabetic();
    }
    flush_latin(&mut latin_word, &mut tenths);
    tenths
}

fn has_kana(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x3040..=0x30FF))
}

/// Splits a clean display line into `LyricWord` entries with exact UTF-16 offsets, spread over
/// `start_ms..end_ms` by how many syllables each word has.
fn build_timed_words(text: &str, start_ms: i64, end_ms: i64, final_hold_tenths: i64) -> Vec<LyricWord> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut slices: Vec<(usize, usize, String)> = Vec::new();
    if trimmed.chars().any(char::is_whitespace) {
        let mut idx = 0usize;
        let bytes = trimmed.as_bytes();
        while idx < bytes.len() {
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx >= bytes.len() {
                break;
            }
            let start = idx;
            while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            let token = trimmed[start..idx].to_string();
            slices.push((start, idx, token));
        }
    } else if trimmed.chars().any(is_cjk_or_kana) {
        for (byte_idx, ch) in trimmed.char_indices() {
            let end_idx = byte_idx + ch.len_utf8();
            slices.push((byte_idx, end_idx, ch.to_string()));
        }
    } else {
        slices.push((0, trimmed.len(), trimmed.to_string()));
    }

    if slices.is_empty() {
        return Vec::new();
    }

    let end_ms = end_ms.max(start_ms + 120);
    let japanese = has_kana(trimmed);
    let n_words = slices.len();
    // Even a word with no vowel (`brr`, `tsk`) takes a moment to sing; a mid-line comma leaves a
    // short breath, and the final word of a multi-word line holds the phrase ending on slower
    // songs (not on unspaced per-character CJK lines, where one character is not a whole word).
    let is_spaced = trimmed.chars().any(char::is_whitespace);
    let weights: Vec<i64> = slices
        .iter()
        .enumerate()
        .map(|(i, (_, _, tok))| {
            let base = syllable_tenths(tok, japanese).max(5);
            let hold = if is_spaced { final_hold_tenths } else { final_hold_tenths / 2 };
            let bonus = if n_words >= 3 && i + 1 == n_words {
                hold
            } else if i + 1 < n_words && tok.ends_with([',', '，', '、', ';', '?', '!']) {
                6
            } else {
                0
            };
            base + bonus
        })
        .collect();
    let total_weight: i64 = weights.iter().sum::<i64>().max(1);
    let duration = end_ms - start_ms;

    let mut before = 0i64;
    slices
        .into_iter()
        .zip(&weights)
        .map(|((byte_start, byte_end, tok), weight)| {
            let word_start = start_ms + duration * before / total_weight;
            before += weight;
            LyricWord {
                text: tok,
                start_ms: word_start,
                end_ms: (start_ms + duration * before / total_weight).max(word_start + 1),
                utf16_start: trimmed[..byte_start].encode_utf16().count() as u32,
                utf16_len: trimmed[byte_start..byte_end].encode_utf16().count() as u32,
            }
        })
        .collect()
}

/// Shouts sung over the lead vocal. Other bracketed words usually answer it, one after the other.
const AD_LIBS: [&str; 10] = ["ah", "hey", "la", "na", "oh", "ooh", "uh", "woo", "yeah", "yeh"];

fn is_ad_lib(text: &str) -> bool {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .all(|w| AD_LIBS.iter().any(|a| w.eq_ignore_ascii_case(a)))
}

/// A gap this long holds an instrumental break, so it says nothing about how fast words come.
const PACE_MAX_GAP_MS: i64 = 8000;
/// Lines shorter than this (in tenths of a syllable) say too little about the pace.
const PACE_MIN_TENTHS: i64 = 30;
/// Milliseconds per syllable when a song has no line to measure it from.
const DEFAULT_PACE_MS: i64 = 300;
/// At this pace or faster a line is sung right up to the next one (rap, fast pop).
const FAST_PACE_MS: i64 = 200;
/// At this pace or slower a line leaves 15% of its gap for breath and held notes (ballads).
const SLOW_PACE_MS: i64 = 450;
/// A line is sung at most this much slower than the song's own pace (tenths), so a line before
/// a break doesn't stretch over it.
const PACE_SLACK_TENTHS: i64 = 11;

/// Milliseconds the song's lines take per syllable, from line timing alone: the median of
/// every line's gap to the next one.
fn song_pace_ms(lines: &[LyricLine], gaps: &[i64]) -> i64 {
    let mut paces: Vec<i64> = lines
        .iter()
        .zip(gaps)
        .filter_map(|(line, &gap)| {
            let tenths = syllable_tenths(&line.text, has_kana(&line.text));
            (gap < PACE_MAX_GAP_MS && tenths >= PACE_MIN_TENTHS).then(|| gap * 10 / tenths)
        })
        .collect();
    paces.sort_unstable();
    paces.get(paces.len() / 2).copied().unwrap_or(DEFAULT_PACE_MS)
}

/// Gives lines from line-synced sources an estimated per-word timing so they still sweep word
/// by word. Run only after a source is chosen: the cross-check must see real timing alone.
pub fn estimate_word_timing(lines: &mut [LyricLine]) {
    // Time to the next line's start; the last line keeps the end its source gave it.
    let gaps: Vec<i64> = (0..lines.len())
        .map(|i| {
            let start = lines[i].start_ms;
            let next = lines[i + 1..].iter().map(|l| l.start_ms).find(|&s| s > start);
            next.unwrap_or(lines[i].end_ms) - start
        })
        .collect();
    let pace_ms = song_pace_ms(lines, &gaps);
    for (line, &gap) in lines.iter_mut().zip(&gaps).filter(|(l, _)| l.words.is_empty()) {
        // Ad-libs overlap the lead, so they must not take a share of its time.
        if let Some(((main, _), (back, _))) = split_brackets(&line.text, &[]) {
            if !main.is_empty() && !back.is_empty() && is_ad_lib(&back) {
                let mut background = LyricLine {
                    text: back,
                    romanized_text: None,
                    background: None,
                    ..line.clone()
                };
                estimate_words(&mut background, gap, pace_ms);
                line.text = main;
                line.background = Some(Box::new(background));
            }
        }
        estimate_words(line, gap, pace_ms);
    }
}

/// True when `text` repeats the same word three or more times in a row (`bad, bad, bad...`,
/// `yeah yeah yeah`, `허우적대 허우적대 허우적대`): hooks chant those on the beat across the bar rather
/// than rushing them at rap-verse syllable speed.
fn has_chant_run(text: &str) -> bool {
    let mut prev = String::new();
    let mut run = 0usize;
    for raw in text.split_whitespace() {
        let word: String = raw
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        if word.is_empty() {
            continue;
        }
        if word == prev {
            run += 1;
            if run >= 3 {
                return true;
            }
        } else {
            prev = word;
            run = 1;
        }
    }
    false
}

/// Times the words of `line` from its start, `gap_ms` to the next line and the song's pace.
fn estimate_words(line: &mut LyricLine, gap_ms: i64, pace_ms: i64) {
    let tenths = syllable_tenths(&line.text, has_kana(&line.text)).max(5);
    // Slower songs leave more of the gap to breath and held notes.
    let slow = (pace_ms - FAST_PACE_MS).clamp(0, SLOW_PACE_MS - FAST_PACE_MS);
    let fill_pct = 100 - 15 * slow / (SLOW_PACE_MS - FAST_PACE_MS);
    let final_hold = 8 * slow / (SLOW_PACE_MS - FAST_PACE_MS);
    let at_pace = tenths * pace_ms * PACE_SLACK_TENTHS / 100;
    let filled = gap_ms * fill_pct / 100;
    let vocal = if gap_ms < INTERLUDE_MIN_MS && has_chant_run(&line.text) {
        filled
    } else {
        filled.min(at_pace)
    }
    .max(120);
    line.words = build_timed_words(&line.text, line.start_ms, line.start_ms + vocal, final_hold);
    // Interlude dots start at `end_ms`, never while the line is still sung.
    if let Some(last) = line.words.last() {
        line.end_ms = line.end_ms.max(last.end_ms);
    }
}

/// Maps a secondary line (such as `x-roman` or auto-romanized text) onto the exact
/// piecewise-linear vocal timing curve of `ref_words` (preserving fast bursts, mid-line
/// pauses, and held notes instead of smearing uniformly across `[start_ms..end_ms]`).
pub fn map_text_to_syllable_curve(
    text: &str,
    ref_words: &[LyricWord],
    fallback_end: i64,
) -> Vec<LyricWord> {
    // No real timing to map onto: stay untimed rather than invent a sweep.
    if ref_words.is_empty() {
        return Vec::new();
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut slices: Vec<(usize, usize, String)> = Vec::new();
    let mut idx = 0usize;
    let bytes = trimmed.as_bytes();
    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let start = idx;
        while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        slices.push((start, idx, trimmed[start..idx].to_string()));
    }
    if slices.is_empty() {
        return Vec::new();
    }

    // Exact 1-to-1 token match: copy real syllable timestamps verbatim
    if slices.len() == ref_words.len() {
        return slices
            .into_iter()
            .zip(ref_words.iter())
            .map(|((bs, be, tok), rw)| LyricWord {
                text: tok,
                start_ms: rw.start_ms,
                end_ms: rw.end_ms,
                utf16_start: trimmed[..bs].encode_utf16().count() as u32,
                utf16_len: trimmed[bs..be].encode_utf16().count() as u32,
            })
            .collect();
    }

    // Piecewise-linear vocal time lookup over `ref_words`
    let ref_weights: Vec<f64> = ref_words
        .iter()
        .map(|rw| {
            let mut w = 0usize;
            for c in rw.text.chars() {
                // A kana is one mora (~2 romaji letters); a kanji or hangul block reads longer.
                if matches!(c as u32, 0x3040..=0x30FF) {
                    w += 1;
                } else if is_cjk_or_kana(c) {
                    w += 2;
                } else if c.is_alphanumeric() {
                    w += 1;
                }
            }
            w.max(1) as f64
        })
        .collect();
    let ref_total: f64 = ref_weights.iter().sum::<f64>().max(1.0);

    let time_at_frac = |f: f64, is_end: bool| -> i64 {
        let target = (f.clamp(0.0, 1.0)) * ref_total;
        let mut acc = 0.0f64;
        for (i, rw) in ref_words.iter().enumerate() {
            let w = ref_weights[i];
            let next_acc = acc + w;
            if target <= next_acc || i + 1 == ref_words.len() {
                let local = ((target - acc) / w).clamp(0.0, 1.0);
                if !is_end && local <= 0.001 {
                    return rw.start_ms;
                }
                return rw.start_ms + (((rw.end_ms - rw.start_ms) as f64) * local).round() as i64;
            }
            acc = next_acc;
        }
        fallback_end
    };

    let tok_weights: Vec<f64> = slices
        .iter()
        .map(|(_, _, tok)| {
            tok.chars().filter(|c| c.is_alphanumeric()).count().max(1) as f64
        })
        .collect();
    let tok_total: f64 = tok_weights.iter().sum::<f64>().max(1.0);

    let mut cum = 0.0f64;
    slices
        .into_iter()
        .enumerate()
        .map(|(i, (bs, be, tok))| {
            let f0 = cum / tok_total;
            cum += tok_weights[i];
            let f1 = cum / tok_total;
            let ws = time_at_frac(f0, false);
            let we = time_at_frac(f1, true).max(ws + 50);
            LyricWord {
                text: tok,
                start_ms: ws,
                end_ms: we,
                utf16_start: trimmed[..bs].encode_utf16().count() as u32,
                utf16_len: trimmed[bs..be].encode_utf16().count() as u32,
            }
        })
        .collect()
}

fn parse_enhanced_words(body: &str, line_end_ms: i64, offset_ms: i64) -> Option<(String, Vec<LyricWord>)> {
    if !body.contains('<') {
        return None;
    }
    let mut tagged: Vec<(i64, String)> = Vec::new();
    let mut rest = body;
    while let Some(lt) = rest.find('<') {
        let after_lt = &rest[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        let tag = &after_lt[..gt];
        if let Some(ts) = parse_mm_ss_frac(tag) {
            let after_gt = &after_lt[gt + 1..];
            let next_lt = after_gt.find('<').unwrap_or(after_gt.len());
            let seg = &after_gt[..next_lt];
            tagged.push(((ts - offset_ms).max(0), unescape_xml(seg)));
            rest = &after_gt[next_lt..];
        } else {
            rest = &after_lt[gt + 1..];
        }
    }
    if tagged.is_empty() {
        return None;
    }

    let mut clean = String::new();
    let mut words = Vec::with_capacity(tagged.len());
    for i in 0..tagged.len() {
        let (w_start, ref seg) = tagged[i];
        let trimmed_seg = seg.trim_matches('\r');
        if trimmed_seg.is_empty() {
            continue;
        }
        let utf16_start = clean.encode_utf16().count() as u32;
        clean.push_str(trimmed_seg);
        let utf16_len = trimmed_seg.encode_utf16().count() as u32;
        let w_end = tagged
            .get(i + 1)
            .map(|(ts, _)| *ts)
            .unwrap_or(line_end_ms)
            .max(w_start + 60);
        words.push(LyricWord {
            text: trimmed_seg.trim().to_string(),
            start_ms: w_start,
            end_ms: w_end,
            utf16_start,
            utf16_len,
        });
    }
    let clean_trimmed = clean.trim().to_string();
    if clean_trimmed.is_empty() || words.is_empty() {
        None
    } else {
        Some((clean_trimmed, words))
    }
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    if lrc.trim().is_empty() {
        return Vec::new();
    }

    let mut offset_ms: i64 = 0;
    let mut raw_entries: Vec<(i64, String)> = Vec::new();

    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        if rest.is_empty() {
            continue;
        }
        if let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some(val) = inner
                .strip_prefix("offset:")
                .or_else(|| inner.strip_prefix("OFFSET:"))
            {
                if let Ok(parsed) = val.trim().parse::<i64>() {
                    offset_ms = parsed;
                    continue;
                }
            }
        }
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            if let Some(close) = rest.find(']') {
                let tag = &rest[1..close];
                if let Some(ms) = parse_mm_ss_frac(tag) {
                    timestamps.push(ms);
                    rest = rest[close + 1..].trim_start();
                    continue;
                }
            }
            break;
        }
        if timestamps.is_empty() {
            continue;
        }
        for ts in timestamps {
            raw_entries.push(((ts - offset_ms).max(0), rest.trim().to_string()));
        }
    }

    raw_entries.sort_by_key(|(ts, _)| *ts);

    let mut lines = Vec::new();
    for i in 0..raw_entries.len() {
        let (start_ms, ref body) = raw_entries[i];
        if body.is_empty() {
            continue;
        }
        let next_start = raw_entries
            .get(i + 1)
            .map(|(ts, _)| *ts)
            .unwrap_or(start_ms + 6000);
        let gap = next_start.saturating_sub(start_ms);
        let natural_end = if gap > 8000 {
            let clean_tmp = strip_word_tags(body);
            let est = (clean_tmp.chars().count() as i64 * 260).clamp(3200, 7500);
            start_ms + est
        } else {
            next_start.saturating_sub(60).max(start_ms + 300)
        };

        let (clean, words) = if let Some((c, w)) = parse_enhanced_words(body, natural_end, offset_ms)
        {
            (c, w)
        } else {
            let clean = strip_word_tags(body);
            if clean.is_empty() {
                continue;
            }
            // Line-only LRC: words stay empty here, see `estimate_word_timing`.
            (clean, Vec::new())
        };

        let end_ms = words.last().map(|w| w.end_ms).unwrap_or(natural_end);

        lines.push(LyricLine {
            start_ms,
            end_ms,
            text: clean,
            words,
            romanized_text: None,
            romanized_words: Vec::new(),
            background: None,
        });
    }

    lines
}

fn parse_timing_tag(tag: &str) -> Option<(i64, i64)> {
    let mut parts = tag.split(',');
    let start = parts.next()?.parse().ok()?;
    let dur = parts.next()?.parse().ok()?;
    parts.next()?.parse::<i64>().ok()?;
    parts.next().is_none().then_some((start, dur))
}

/// Splits `<s,d,0>text<s,d,0>text` into `(start, duration, text)`. Brackets that are not
/// timing tags stay part of the lyric.
fn split_timed_segments(body: &str, open: char, close: char) -> Vec<(i64, i64, &str)> {
    let mut tags: Vec<(usize, usize, i64, i64)> = Vec::new();
    for (pos, _) in body.match_indices(open) {
        if let Some(len) = body[pos + 1..].find(close) {
            if let Some((start, dur)) = parse_timing_tag(&body[pos + 1..pos + 1 + len]) {
                tags.push((pos, pos + len + 2, start, dur));
            }
        }
    }
    tags.iter()
        .enumerate()
        .map(|(i, &(_, text_from, start, dur))| {
            let text_to = tags.get(i + 1).map_or(body.len(), |t| t.0);
            (start, dur, &body[text_from..text_to])
        })
        .collect()
}

/// Joins `(start_ms, end_ms, text)` pieces into one line with UTF-16 offsets per timed word.
fn assemble_line<'a>(pieces: impl Iterator<Item = (i64, i64, &'a str)>) -> (String, Vec<LyricWord>) {
    let mut text = String::new();
    let mut words = Vec::new();
    for (start_ms, end_ms, piece) in pieces {
        let piece = unescape_xml(piece);
        let piece = piece.as_str();
        let piece = if text.is_empty() { piece.trim_start() } else { piece };
        if !piece.trim().is_empty() {
            words.push(LyricWord {
                text: piece.trim().to_string(),
                start_ms,
                end_ms,
                utf16_start: text.encode_utf16().count() as u32,
                utf16_len: piece.trim_end().encode_utf16().count() as u32,
            });
        }
        text.push_str(piece);
    }
    text.truncate(text.trim_end().len());
    (text, words)
}

/// Parses word-timed NetEase YRC `[start,dur](wordStart,dur,0)word` and Kugou KRC
/// `[start,dur]<offsetInLine,dur,0>word`. `romaji` is per timed line, per tag (may be empty).
pub fn parse_word_lyrics(raw: &str, romaji: &[Vec<String>]) -> Vec<LyricLine> {
    let mut offset_ms = 0i64;
    let mut timed_index = 0usize;
    let mut lines = Vec::new();

    for raw_line in raw.lines() {
        let Some((header, body)) = raw_line
            .trim()
            .strip_prefix('[')
            .and_then(|l| l.split_once(']'))
        else {
            continue;
        };
        if let Some(val) = header.strip_prefix("offset:") {
            offset_ms = val.trim().parse().unwrap_or(0);
            continue;
        }
        let Some((line_start, line_dur)) = header.split_once(',').and_then(|(a, b)| {
            Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?))
        }) else {
            continue;
        };
        let index = timed_index;
        timed_index += 1;

        let relative = body.starts_with('<');
        let segments = if relative {
            split_timed_segments(body, '<', '>')
        } else {
            split_timed_segments(body, '(', ')')
        };
        let base = if relative { line_start } else { 0 } - offset_ms;
        let timed = |start: i64, dur: i64| {
            let start = (base + start).max(0);
            (start, start + dur.max(0))
        };

        let (text, words) = assemble_line(segments.iter().map(|&(s, d, t)| {
            let (start, end) = timed(s, d);
            (start, end, t)
        }));
        if words.is_empty() {
            continue;
        }

        let (rom_text, rom_words) = match romaji.get(index) {
            Some(syllables) if syllables.len() == segments.len() => {
                let spaced: Vec<String> =
                    syllables.iter().map(|r| format!("{} ", r.trim())).collect();
                assemble_line(segments.iter().zip(&spaced).map(|(&(s, d, _), r)| {
                    let (start, end) = timed(s, d);
                    (start, end, if r.trim().is_empty() { "" } else { r.as_str() })
                }))
            }
            _ => (String::new(), Vec::new()),
        };

        let start_ms = words[0].start_ms;
        let end_ms = words
            .last()
            .map_or(line_start + line_dur - offset_ms, |w| w.end_ms);
        lines.push(LyricLine {
            start_ms,
            end_ms,
            text,
            words,
            romanized_text: (!rom_text.is_empty()).then_some(rom_text),
            romanized_words: rom_words,
            background: None,
        });
    }

    lines.sort_by_key(|l| l.start_ms);
    lines
}

/// One side of a line after separating bracketed backing vocals.
type Part = (String, Vec<LyricWord>);

/// Splits `text` into what is outside brackets and what is inside them, keeping each word's
/// timing and re-basing its offsets. `None` when there are no brackets.
fn split_brackets(text: &str, words: &[LyricWord]) -> Option<(Part, Part)> {
    if !text.contains(['(', '\u{FF08}']) {
        return None;
    }
    let mut sides = [String::new(), String::new()];
    // Per UTF-16 unit of `text`: which side it went to and where it landed there.
    let mut moved: Vec<Option<(usize, u32)>> = Vec::new();
    let mut depth = 0usize;
    for c in text.chars() {
        let mut target = None;
        match c {
            '(' | '\u{FF08}' => {
                depth += 1;
                if !sides[1].is_empty() && !sides[1].ends_with(' ') {
                    sides[1].push(' ');
                }
            }
            ')' | '\u{FF09}' => depth = depth.saturating_sub(1),
            _ => {
                let side = usize::from(depth > 0);
                let out = &mut sides[side];
                if !c.is_whitespace() {
                    target = Some((side, out.encode_utf16().count() as u32));
                    out.push(c);
                } else if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
        }
        for unit in 0..c.len_utf16() as u32 {
            moved.push(target.map(|(side, at)| (side, at + unit)));
        }
    }

    let [main, back] = [0, 1].map(|side| {
        let out = sides[side].trim_end().to_string();
        let utf16: Vec<u16> = out.encode_utf16().collect();
        let kept = words
            .iter()
            .filter_map(|w| {
                let range = w.utf16_start as usize..(w.utf16_start + w.utf16_len) as usize;
                let mut at = moved
                    .get(range)?
                    .iter()
                    .filter_map(|m| m.filter(|(s, _)| *s == side).map(|(_, at)| at));
                let first = at.next()?;
                let end = at.last().unwrap_or(first) + 1;
                Some(LyricWord {
                    text: String::from_utf16_lossy(&utf16[first as usize..end as usize]),
                    utf16_start: first,
                    utf16_len: end - first,
                    ..w.clone()
                })
            })
            .collect();
        (out, kept)
    });
    Some((main, back))
}

/// A backing vocal as its own line, without the brackets it was written in.
fn unwrap_brackets(mut line: LyricLine) -> LyricLine {
    if let Some(((outside, _), (inside, words))) = split_brackets(&line.text, &line.words) {
        if outside.is_empty() && !inside.is_empty() {
            line.text = inside;
            line.words = words;
        }
    }
    if let Some(rom) = line.romanized_text.take() {
        match split_brackets(&rom, &line.romanized_words) {
            Some(((outside, _), (inside, words))) if outside.is_empty() => {
                line.romanized_text = Some(inside);
                line.romanized_words = words;
            }
            _ => line.romanized_text = Some(rom),
        }
    }
    line
}

/// Moves bracketed backing vocals out of the main lyric into `LyricLine::background`. A line
/// that is nothing but brackets joins the previous line only while that one is still sung.
pub fn split_background(lines: &mut Vec<LyricLine>) {
    let mut out: Vec<LyricLine> = Vec::with_capacity(lines.len());
    for mut line in lines.drain(..) {
        if let Some(bg) = line.background.take() {
            line.background = Some(Box::new(unwrap_brackets(*bg)));
            out.push(line);
            continue;
        }
        let Some(((main, main_words), (back, back_words))) =
            split_brackets(&line.text, &line.words)
        else {
            out.push(line);
            continue;
        };
        if main.is_empty() {
            match out.last_mut() {
                Some(prev) if prev.background.is_none() && prev.end_ms > line.start_ms => {
                    prev.end_ms = prev.end_ms.max(line.end_ms);
                    prev.background = Some(Box::new(unwrap_brackets(line)));
                }
                _ => out.push(line),
            }
            continue;
        }
        if back.is_empty() {
            out.push(line);
            continue;
        }
        // Provided romanization is only kept if it marks the same split; else it is redone.
        let (rom, back_rom) = match line
            .romanized_text
            .as_deref()
            .and_then(|r| split_brackets(r, &line.romanized_words))
        {
            Some((m, b)) => (Some(m), Some(b)),
            None => (None, None),
        };
        let start_ms = back_words.first().map_or(line.start_ms, |w| w.start_ms);
        let end_ms = back_words.last().map_or(line.end_ms, |w| w.end_ms);
        let (back_rom_text, back_rom_words) = back_rom.map_or((None, Vec::new()), |(t, w)| (Some(t), w));
        line.background = Some(Box::new(LyricLine {
            start_ms,
            end_ms,
            text: back,
            words: back_words,
            romanized_text: back_rom_text,
            romanized_words: back_rom_words,
            background: None,
        }));
        (line.romanized_text, line.romanized_words) =
            rom.map_or((None, Vec::new()), |(t, w)| (Some(t), w));
        line.text = main;
        line.words = main_words;
        out.push(line);
    }
    *lines = out;
}

/// During a long silent stretch, returns a placeholder line of three dots that fill across the gap.
pub fn interlude_line(lines: &[LyricLine], current_ms: i64) -> Option<LyricLine> {
    let next = lines.partition_point(|l| l.start_ms <= current_ms);
    let gap_start = match next.checked_sub(1) {
        Some(prev) => lines[prev].end_ms,
        None => 0,
    };
    let gap_end = lines.get(next)?.start_ms;
    if gap_end - gap_start < INTERLUDE_MIN_MS || current_ms < gap_start {
        return None;
    }
    let step = (gap_end - gap_start) / 3;
    let (text, words) = assemble_line((0..3).map(|i| {
        let start = gap_start + step * i;
        (start, start + step, "\u{25CF}  ")
    }));
    Some(LyricLine {
        start_ms: gap_start,
        end_ms: gap_end,
        text,
        words,
        romanized_text: None,
        romanized_words: Vec::new(),
        background: None,
    })
}

pub fn find_active_line_index(lines: &[LyricLine], current_ms: i64) -> Option<usize> {
    if lines.is_empty() || current_ms < lines[0].start_ms {
        return None;
    }
    let idx = lines.partition_point(|l| l.start_ms <= current_ms);
    idx.checked_sub(1)
}

/// Returns `(utf16_char_index, fraction_within_word_0_to_1)` for karaoke sweep clipping.
pub fn karaoke_progress(words: &[LyricWord], current_ms: i64) -> Option<(u32, u32, f32)> {
    if words.is_empty() {
        return None;
    }
    if current_ms <= words[0].start_ms {
        return Some((0, 0, 0.0));
    }
    for w in words {
        if current_ms < w.end_ms {
            let span = (w.end_ms - w.start_ms).max(1) as f32;
            let p = ((current_ms - w.start_ms) as f32 / span).clamp(0.0, 1.0);
            return Some((w.utf16_start, w.utf16_len, p));
        }
    }
    let last = words.last()?;
    Some((last.utf16_start, last.utf16_len, 1.0))
}

/// Whether provided romanization is readable Latin text. Some services (Kugou for Korean songs)
/// ship Chinese characters that imitate the sound instead.
pub fn is_latin_romanization(text: &str) -> bool {
    detect_song_language(text) == SongLanguage::Other
}

fn is_cjk_phonetic_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x309F | 0x30A0..=0x30FF | 0xAC00..=0xD7AF | 0x4E00..=0x9FFF | 0x3400..=0x4DBF
    )
}

fn has_standalone_kanji(text: &str, target: char) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let is_kanji = |c: char| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3005);
    chars.iter().enumerate().any(|(i, &c)| {
        c == target
            && !(i > 0 && is_kanji(chars[i - 1]))
            && !(i + 1 < chars.len() && is_kanji(chars[i + 1]))
    })
}

fn has_word_ci(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphabetic())
        .any(|tok| tok.eq_ignore_ascii_case(word))
}

/// Validates structural integrity of provider-supplied romanization (AMLL `x-roman` or Kugou KRC).
/// Rejects non-Latin output, truncated/incomplete romaji, or abnormally long text (e.g. translations
/// mistakenly stored in the romaji slot). Specific word-level kanji misreadings (e.g. `君` -> `kun`)
/// are patched in place by `patch_provider_romaji_line` so the rest of the provider's romaji stays intact.
pub fn validate_provider_romaji(original: &str, romaji: &str, _lang: SongLanguage) -> bool {
    let rom = romaji.trim();
    let orig = original.trim();
    if rom.is_empty() || rom == orig || !is_latin_romanization(rom) {
        return false;
    }

    let phonetic_count = orig.chars().filter(|&c| is_cjk_phonetic_char(c)).count();
    let orig_latin = orig.chars().filter(|c| c.is_ascii_alphabetic()).count();
    let rom_latin = rom.chars().filter(|c| c.is_ascii_alphabetic()).count();

    if rom_latin == 0 {
        return false;
    }

    if phonetic_count >= 3 {
        // Truncated/missing coverage (e.g. Kugou KRC only covering part of a line)
        if rom_latin < orig_latin + phonetic_count {
            return false;
        }
        // Suspiciously verbose (e.g. an English translation accidentally stored as romaji)
        if rom_latin > orig_latin + phonetic_count * 7 + 8 {
            return false;
        }
    }

    true
}

/// Replaces whole ASCII word occurrences matching `from_ci` inside `line.romanized_text`
/// while preserving capitalization and keeping `line.romanized_words` UTF-16 offsets & timings exact.
fn replace_romaji_word_in_line(line: &mut LyricLine, from_ci: &str, to_lower: &str) {
    let Some(text) = line.romanized_text.clone() else {
        return;
    };

    // Find all whole-word ASCII matches as (byte_start, byte_end, utf16_start, utf16_end)
    let mut matches: Vec<(usize, usize, u32, u32)> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut utf16_pos = 0u32;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        let ch_u16 = ch.len_utf16() as u32;
        if ch.is_ascii_alphabetic() {
            let start_b = i;
            let start_u16 = utf16_pos;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
                utf16_pos += 1;
            }
            let tok = &text[start_b..i];
            if tok.eq_ignore_ascii_case(from_ci) {
                matches.push((start_b, i, start_u16, utf16_pos));
            }
        } else {
            i += ch_len;
            utf16_pos += ch_u16;
        }
    }

    if matches.is_empty() {
        return;
    }

    let mut new_text = text;
    // Apply from right to left so earlier offsets remain valid
    for (start_b, end_b, start_u16, end_u16) in matches.into_iter().rev() {
        let orig_tok = &new_text[start_b..end_b];
        let replacement = if orig_tok.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            let mut chars = to_lower.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        } else {
            to_lower.to_string()
        };

        let old_u16_len = (end_u16 - start_u16) as i32;
        let new_u16_len = replacement.encode_utf16().count() as i32;
        let delta = new_u16_len - old_u16_len;

        new_text.replace_range(start_b..end_b, &replacement);

        for w in &mut line.romanized_words {
            let w_start = w.utf16_start;
            let w_end = w.utf16_start + w.utf16_len;
            if w_start >= end_u16 {
                w.utf16_start = (w_start as i32 + delta).max(0) as u32;
            } else if w_end > start_u16 {
                // This word overlaps the replaced token
                w.utf16_len = (w.utf16_len as i32 + delta).max(0) as u32;
            }
        }
    }

    // Refresh each romanized word's text slice from the patched line
    let u16_units: Vec<u16> = new_text.encode_utf16().collect();
    for w in &mut line.romanized_words {
        let s = (w.utf16_start as usize).min(u16_units.len());
        let e = ((w.utf16_start + w.utf16_len) as usize).min(u16_units.len());
        if s <= e {
            w.text = String::from_utf16_lossy(&u16_units[s..e]);
        }
    }
    line.romanized_text = Some(new_text);
}

/// Patches known word-level provider romaji misreadings in place (preserving the rest of
/// the provider's curated romaji and exact per-word karaoke timings).
pub fn patch_provider_romaji_line(line: &mut LyricLine, lang: SongLanguage) {
    if lang != SongLanguage::Ja {
        return;
    }
    let Some(rom) = line.romanized_text.as_deref() else {
        return;
    };
    let fix_kun = has_standalone_kanji(&line.text, '君')
        && has_word_ci(rom, "kun")
        && !has_word_ci(rom, "kimi");
    let fix_shi = has_standalone_kanji(&line.text, '私')
        && has_word_ci(rom, "shi")
        && !has_word_ci(rom, "watashi")
        && !has_word_ci(rom, "atashi");

    if fix_kun {
        replace_romaji_word_in_line(line, "kun", "kimi");
    }
    if fix_shi {
        replace_romaji_word_in_line(line, "shi", "watashi");
    }
}

/// The language to romanize one line as. Songs mix languages, and only Han characters are
/// ambiguous: in a Japanese song they are kanji.
pub fn detect_line_language(text: &str, song: SongLanguage) -> SongLanguage {
    match detect_song_language(text) {
        SongLanguage::Zh if song == SongLanguage::Ja => SongLanguage::Ja,
        lang => lang,
    }
}

pub fn detect_song_language(text: &str) -> SongLanguage {
    if text
        .chars()
        .any(|c| matches!(c as u32, 0x3040..=0x309F | 0x30A0..=0x30FF))
    {
        return SongLanguage::Ja;
    }
    if text
        .chars()
        .any(|c| matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F))
    {
        return SongLanguage::Ko;
    }
    if text.chars().any(|c| matches!(c as u32, 0x4E00..=0x9FFF)) {
        return SongLanguage::Zh;
    }
    SongLanguage::Other
}

pub fn format_time(ms: i64) -> String {
    let total_sec = (ms.max(0)) / 1000;
    let m = total_sec / 60;
    let s = total_sec % 60;
    format!("{m}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_html_entities_in_lyrics() {
        assert_eq!(parse_lrc("[00:01.00]Is that what I&apos;m supposed to be")[0].text, "Is that what I'm supposed to be");
        assert_eq!(parse_lrc("[00:01.00]I&amp;apos;m &amp; you")[0].text, "I'm & you");
        let e = parse_lrc("[00:01.00]<00:01.00>Don&#39;t <00:02.00>stop");
        assert_eq!(e[0].text, "Don't stop");
        assert_eq!(e[0].words[0].text, "Don't");
        let y = parse_word_lyrics("[1000,2000](1000,500,0)I&apos;m (1500,500,0)here", &[]);
        assert_eq!(y[0].text, "I'm here");
    }

    #[test]
    fn parses_standard_and_enhanced_lrc() {
        let lrc = "[00:10.00]Hello world\n[00:14.50]<00:14.50>Second <00:15.00>line";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start_ms, 10_000);
        assert!(lines[0].words.is_empty());
        let mut estimated = lines.clone();
        estimate_word_timing(&mut estimated);
        assert_eq!(estimated[0].words.len(), 2);
        assert_eq!(estimated[0].words[1].text, "world");
        assert!(estimated[0].words[1].end_ms <= estimated[0].end_ms);
        // Real word timing is left alone.
        assert_eq!(estimated[1].words[1].start_ms, 15_000);
        assert_eq!(lines[1].text, "Second line");
        assert_eq!(lines[1].words[0].start_ms, 14_500);
        assert_eq!(lines[1].words[1].start_ms, 15_000);
        assert!(lines[0].end_ms > 10_300 && lines[0].end_ms <= 14_440);
        assert_eq!(find_active_line_index(&lines, 12_000), Some(0));
        assert_eq!(find_active_line_index(&lines, 15_000), Some(1));
    }

    #[test]
    fn ad_libs_do_not_squeeze_the_lead_vocal() {
        let mut lines = parse_lrc(
            "[01:07.17]Iconic heart (hey, hey, hey, hey)
             [01:09.62]Lead line (answer words)",
        );
        estimate_word_timing(&mut lines);
        split_background(&mut lines);
        assert_eq!(lines[0].text, "Iconic heart");
        // Sung for about two seconds, not half of that.
        assert!(lines[0].words.last().unwrap().end_ms >= 69_000);
        assert_eq!(lines[0].background.as_ref().unwrap().words.len(), 4);
        // A bracketed answer still follows its lead.
        let answer = lines[1].background.as_ref().unwrap();
        assert!(answer.words[0].start_ms >= lines[1].words.last().unwrap().end_ms);
    }

    fn starts(line: &LyricLine) -> Vec<i64> {
        line.words.iter().map(|w| w.start_ms).collect()
    }

    #[test]
    fn counts_syllables_per_script() {
        assert_eq!(syllable_tenths("beautiful", false), 30);
        assert_eq!(syllable_tenths("brr", false), 0);
        // Silent trailing `-e`, `-ed`, `-es` vs syllabic `-le`, `-ted`, `-ces`.
        assert_eq!(syllable_tenths("love", false), 10);
        assert_eq!(syllable_tenths("like", false), 10);
        assert_eq!(syllable_tenths("where", false), 10);
        assert_eq!(syllable_tenths("loved", false), 10);
        assert_eq!(syllable_tenths("comes", false), 10);
        assert_eq!(syllable_tenths("table", false), 20);
        assert_eq!(syllable_tenths("blinded", false), 20);
        assert_eq!(syllable_tenths("places", false), 20);
        // Small kana and the long vowel mark do not add a mora; kanji in Japanese reads longer.
        assert_eq!(syllable_tenths("きょう", false), 20);
        assert_eq!(syllable_tenths("ラーメン", false), 30);
        assert_eq!(syllable_tenths("夜", true), 16);
        assert_eq!(syllable_tenths("夜", false), 10);
        assert_eq!(syllable_tenths("사랑해", false), 30);
    }

    #[test]
    fn chanted_repeated_words_fill_the_bar_without_stretching_over_breaks() {
        let mut lines = parse_lrc(
            "[00:02.00]Every time I wanna go and get gone
             [00:04.00]Got the people calling it Photoshop
             [00:06.00]Wake up in Vegas nah she don't stop
             [00:08.00]But she rollin so classic like a Cuban
             [00:10.00]Her voice in my head all I wanna hear
             [00:12.00]Got me writing poems in my zone now
             [00:14.00]Caught in her web yeah she is a spidey
             [00:38.50]She's so bad, bad, bad, bad, bad, bad, bad
             [00:42.26]She's so bad
             [00:44.00]Hey, hey, hey
             [00:56.00]Back to the verse now",
        );
        estimate_word_timing(&mut lines);
        // Fast ~220 ms/syllable verses would cap a 9-syllable line near 40.7 s; the chant fills the bar.
        let hook_end = lines[7].words.last().unwrap().end_ms;
        assert!(hook_end >= 42_200, "hook_end={hook_end}");
        // Repeated words before an instrumental break (>= 5 s) still stop at the song pace.
        let break_end = lines[9].words.last().unwrap().end_ms;
        assert!(break_end < 45_000, "break_end={break_end}");
    }

    #[test]
    fn comma_and_phrase_final_hold_shift_words_without_moving_line_end() {
        let mut plain = parse_lrc(
            "[00:10.00]Hold on hold on
             [00:14.00]Hold on, hold on
             [00:18.00]Never mind find you
             [00:22.00]Slow ballad pacing line",
        );
        estimate_word_timing(&mut plain);
        // A comma after `on,` delays the second `hold` without changing the line's sung duration.
        assert!(
            plain[1].words[2].start_ms - plain[1].start_ms
                > plain[0].words[2].start_ms - plain[0].start_ms
        );
        assert_eq!(
            plain[1].words.last().unwrap().end_ms - plain[1].start_ms,
            plain[0].words.last().unwrap().end_ms - plain[0].start_ms
        );
    }

    #[test]
    fn estimated_words_share_the_line_by_syllables() {
        let mut lines = parse_lrc(
            "[00:10.00]beautiful day
             [00:12.00]one two three four five six seven
             [00:14.00]la la la la la la la
             [00:16.00]end of the song now",
        );
        estimate_word_timing(&mut lines);
        // `beautiful` has three syllables, `day` one.
        let w = &lines[0].words;
        assert_eq!(w[1].start_ms - w[0].start_ms, (w[1].end_ms - w[0].start_ms) * 3 / 4);
        // Repeated words land on an even beat.
        let beats: Vec<i64> = starts(&lines[2]).windows(2).map(|w| w[1] - w[0]).collect();
        assert!(beats.iter().all(|b| (b - beats[0]).abs() <= 1), "{beats:?}");
    }

    #[test]
    fn pace_of_the_song_decides_how_much_of_the_gap_is_sung() {
        // Four syllables every 2 s (500 ms each): a ballad, so 85% of the gap is sung.
        let ballad: String =
            (0..8).map(|i| format!("[00:{:02}.00]la la la la
", 10 + 2 * i)).collect();
        let mut slow = parse_lrc(&ballad);
        estimate_word_timing(&mut slow);
        assert_eq!(slow[0].words.last().unwrap().end_ms, 10_000 + 1_700);
        // 200 ms a syllable: rap or fast pop, sung right up to the next line.
        let rap: String =
            (0..4).map(|i| format!("[00:{:02}.00]la la la la la
", 10 + i)).collect();
        let mut fast = parse_lrc(&rap);
        estimate_word_timing(&mut fast);
        assert_eq!(fast[0].words.last().unwrap().end_ms, 11_000);
    }

    #[test]
    fn a_line_before_a_break_is_sung_at_the_song_pace() {
        let mut lines = parse_lrc(
            "[00:10.00]la la la la
             [00:12.00]la la la la
             [00:14.00]la la la la
             [00:16.00]la la
             [00:40.00]back again",
        );
        estimate_word_timing(&mut lines);
        // 500 ms a syllable, so the two words before the break take 1.1 s, not 20 s.
        assert_eq!(lines[3].words.last().unwrap().end_ms, 16_000 + 1_100);

        // Sixteen syllables every 7.2 s; the line before the break is sung for 7.92 s, longer
        // than the 7.5 s the LRC parser guessed. The interlude dots wait for it.
        let la = "la ".repeat(16);
        let mut long = parse_lrc(&format!(
            "[00:01.00]{la}
[00:08.20]{la}
[00:15.40]{la}
[00:22.60]{la}
[01:00.00]{la}"
        ));
        estimate_word_timing(&mut long);
        let sung_until = long[3].words.last().unwrap().end_ms;
        assert_eq!(sung_until, 22_600 + 7_920);
        assert_eq!(long[3].end_ms, sung_until);
        assert!(interlude_line(&long, sung_until - 100).is_none());
        assert!(interlude_line(&long, sung_until + 100).is_some());
    }

    #[test]
    fn honors_lrc_offset_header() {
        let lrc = "[offset:500]\n[00:10.50]Line one\n[00:14.50]Line two";
        let lines = parse_lrc(lrc);
        assert_eq!(lines[0].start_ms, 10_000);
        assert_eq!(lines[1].start_ms, 14_000);
    }

    #[test]
    fn parses_yrc_and_krc_word_timing() {
        let yrc = "{\"t\":0}\n[1000,900](1000,400,0)(Oh) (1400,500,0)yeah";
        let line = &parse_word_lyrics(yrc, &[])[0];
        assert_eq!(line.text, "(Oh) yeah");
        assert_eq!((line.words[1].start_ms, line.words[1].end_ms), (1400, 1900));
        assert_eq!(line.words[1].utf16_start, 5);

        let krc = "[ti:x]\n[21286,800]<0,368,0>\u{8AB0}<368,432,0>\u{304C}";
        let romaji = vec![vec!["da re ".to_string(), "ga ".to_string()]];
        let line = &parse_word_lyrics(krc, &romaji)[0];
        assert_eq!(line.words[1].start_ms, 21_654);
        assert_eq!(line.romanized_text.as_deref(), Some("da re ga"));
        assert_eq!(line.romanized_words[1].start_ms, 21_654);
    }

    #[test]
    fn shows_interlude_dots_only_in_long_gaps() {
        let lines = parse_word_lyrics("[6000,1000](6000,1000,0)a\n[8000,1000](8000,1000,0)b", &[]);
        assert!(interlude_line(&lines, 3000).is_some());
        assert!(interlude_line(&lines, 7500).is_none());
        assert!(interlude_line(&lines, 9500).is_none());
    }

    #[test]
    fn separates_backing_vocals_and_keeps_their_timing() {
        let yrc = "[1000,2000](1000,500,0)Stay (1500,500,0)(oh (2000,500,0)yeah) (2500,500,0)now\n\
                   [2800,900](2800,900,0)(hey)\n\
                   [9000,900](9000,900,0)(alone)";
        let mut lines = parse_word_lyrics(yrc, &[]);
        split_background(&mut lines);
        assert_eq!(lines[0].text, "Stay now");
        assert_eq!(lines[0].words[1].start_ms, 2500);
        assert_eq!(lines[0].words[1].utf16_start, 5);
        let bg = lines[0].background.as_ref().unwrap();
        assert_eq!(bg.text, "oh yeah");
        assert_eq!((bg.words[0].start_ms, bg.words[1].utf16_start), (1500, 3));
        // Already has backing vocals, and the last one overlaps nothing: both stay lines.
        assert_eq!(lines.len(), 3);

        let mut lines = parse_word_lyrics("[1000,2000](1000,2000,0)main\n[2000,900](2000,900,0)(echo)", &[]);
        split_background(&mut lines);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].background.as_ref().unwrap().text, "echo");
    }

    #[test]
    fn accepts_colon_fraction_stamps() {
        assert_eq!(parse_lrc("[00:01:52]Hi")[0].start_ms, 1520);
    }

    #[test]
    fn detects_languages() {
        assert_eq!(detect_song_language("君の名は あいう"), SongLanguage::Ja);
        assert_eq!(detect_song_language("사랑해요"), SongLanguage::Ko);
        assert_eq!(detect_song_language("你好世界"), SongLanguage::Zh);
        assert_eq!(detect_song_language("Hello world"), SongLanguage::Other);
    }

    #[test]
    fn validates_and_patches_provider_romaji_per_word() {
        // Valid provider romaji passes
        assert!(validate_provider_romaji("君の名は", "kimi no na wa", SongLanguage::Ja));
        assert!(validate_provider_romaji("사랑해요", "saranghaeyo", SongLanguage::Ko));
        assert!(validate_provider_romaji("你好世界", "ni hao shi jie", SongLanguage::Zh));
        // Non-Latin (Kugou Chinese phonetic for Korean) rejected
        assert!(!validate_provider_romaji("보름밤", "啵 楞 半", SongLanguage::Ko));
        // Truncated romaji rejected
        assert!(!validate_provider_romaji("君の名は希望の光だ", "kimi", SongLanguage::Ja));

        // Per-word patching fixes standalone 君 -> kun without discarding the rest of the line
        let mut line = LyricLine {
            start_ms: 0,
            end_ms: 4000,
            text: "君の名は".into(),
            romanized_text: Some("Kun no na wa".into()),
            words: vec![],
            romanized_words: vec![
                LyricWord { text: "Kun".into(), start_ms: 0, end_ms: 1000, utf16_start: 0, utf16_len: 3 },
                LyricWord { text: "no".into(), start_ms: 1000, end_ms: 2000, utf16_start: 4, utf16_len: 2 },
                LyricWord { text: "na".into(), start_ms: 2000, end_ms: 3000, utf16_start: 7, utf16_len: 2 },
                LyricWord { text: "wa".into(), start_ms: 3000, end_ms: 4000, utf16_start: 10, utf16_len: 2 },
            ],
            background: None,
        };
        patch_provider_romaji_line(&mut line, SongLanguage::Ja);
        assert_eq!(line.romanized_text.as_deref(), Some("Kimi no na wa"));
        assert_eq!(line.romanized_words[0].text, "Kimi");
        assert_eq!((line.romanized_words[0].utf16_start, line.romanized_words[0].utf16_len), (0, 4));
        assert_eq!(line.romanized_words[1].text, "no");
        assert_eq!((line.romanized_words[1].utf16_start, line.romanized_words[1].utf16_len), (5, 2));
        assert_eq!(line.romanized_words[3].text, "wa");
        assert_eq!((line.romanized_words[3].utf16_start, line.romanized_words[3].utf16_len), (11, 2));

        // Multi-kanji compound 君臨 with "kunrin" is NOT patched
        let mut compound = LyricLine {
            start_ms: 0,
            end_ms: 2000,
            text: "君臨する".into(),
            romanized_text: Some("kunrin suru".into()),
            words: vec![],
            romanized_words: vec![],
            background: None,
        };
        patch_provider_romaji_line(&mut compound, SongLanguage::Ja);
        assert_eq!(compound.romanized_text.as_deref(), Some("kunrin suru"));
    }
}
