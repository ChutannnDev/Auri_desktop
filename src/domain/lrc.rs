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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits a clean display line into timed `LyricWord` entries with exact UTF-16 offsets.
pub fn build_timed_words(text: &str, start_ms: i64, end_ms: i64) -> Vec<LyricWord> {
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
    let weights: Vec<i64> = slices
        .iter()
        .map(|(_, _, tok)| {
            let mut w = 0i64;
            for c in tok.chars() {
                if is_cjk_or_kana(c) {
                    w += 2;
                } else if c.is_alphanumeric() {
                    w += 1;
                }
            }
            w.max(1)
        })
        .collect();
    let total_weight: i64 = weights.iter().sum::<i64>().max(1);
    let duration = end_ms - start_ms;

    let mut cursor = start_ms;
    let count = slices.len();
    slices
        .into_iter()
        .enumerate()
        .map(|(i, (byte_start, byte_end, tok))| {
            let utf16_start = trimmed[..byte_start].encode_utf16().count() as u32;
            let utf16_len = trimmed[byte_start..byte_end].encode_utf16().count() as u32;
            let is_last = i + 1 == count;
            let slice_ms = if is_last {
                end_ms.max(start_ms) - cursor
            } else {
                (duration * weights[i]) / total_weight
            };
            let word_start = cursor;
            let word_end = if is_last {
                end_ms.max(word_start + 80)
            } else {
                word_start + slice_ms.max(60)
            };
            cursor = word_end;
            LyricWord {
                text: tok,
                start_ms: word_start,
                end_ms: word_end,
                utf16_start,
                utf16_len,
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

/// Gives lines from line-synced sources an estimated per-word timing so they still sweep word
/// by word. Run only after a source is chosen: the cross-check must see real timing alone.
pub fn estimate_word_timing(lines: &mut [LyricLine]) {
    for line in lines.iter_mut().filter(|l| l.words.is_empty()) {
        // Ad-libs overlap the lead, so they must not take a share of its time.
        if let Some(((main, _), (back, _))) = split_brackets(&line.text, &[]) {
            if !main.is_empty() && !back.is_empty() && is_ad_lib(&back) {
                let mut background = LyricLine {
                    text: back,
                    romanized_text: None,
                    background: None,
                    ..line.clone()
                };
                background.words = estimate_words(&background);
                line.text = main;
                line.background = Some(Box::new(background));
            }
        }
        line.words = estimate_words(line);
    }
}

fn estimate_words(line: &LyricLine) -> Vec<LyricWord> {
    let units: i64 = line
        .text
        .chars()
        .map(|c| {
            if is_cjk_or_kana(c) {
                2
            } else {
                i64::from(c.is_alphanumeric())
            }
        })
        .sum();
    // Singers finish before the breath ahead of the next line, so don't stretch to it.
    let vocal_est = 280 + units.max(1) * 185;
    let span = line.end_ms - line.start_ms;
    let budget = if span > 1740 { (span + 60) * 82 / 100 } else { span };
    let vocal = budget.min(vocal_est).max(320).min(span.max(120));
    build_timed_words(&line.text, line.start_ms, line.start_ms + vocal)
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
            tagged.push(((ts - offset_ms).max(0), seg.to_string()));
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
}
