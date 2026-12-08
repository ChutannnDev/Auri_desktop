use super::lrc::map_text_to_syllable_curve;
use super::{LyricLine, LyricWord};

/// Parses a TTML timestamp like `00:01:23.456`, `01:23.45`, `83.45s`, or `1200ms` into milliseconds.
pub fn parse_ttml_time(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(ms_str) = s.strip_suffix("ms") {
        return ms_str.trim().parse::<f64>().ok().map(|v| v.round() as i64);
    }
    if let Some(sec_str) = s.strip_suffix('s') {
        return sec_str
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v * 1000.0).round() as i64);
    }

    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        1 => parts[0]
            .parse::<f64>()
            .ok()
            .map(|v| (v * 1000.0).round() as i64),
        2 => {
            let m: i64 = parts[0].parse().ok()?;
            let sec: f64 = parts[1].parse().ok()?;
            Some(m * 60_000 + (sec * 1000.0).round() as i64)
        }
        3 => {
            let h: i64 = parts[0].parse().ok()?;
            let m: i64 = parts[1].parse().ok()?;
            let sec: f64 = parts[2].parse().ok()?;
            Some(h * 3_600_000 + m * 60_000 + (sec * 1000.0).round() as i64)
        }
        _ => None,
    }
}

/// Decodes XML/HTML entities in lyric text. Some providers double-escape (`&amp;apos;`),
/// so a second pass runs when the first one still leaves an entity behind.
pub(crate) fn unescape_xml(s: &str) -> String {
    let once = unescape_once(s);
    if once.len() < s.len() && once.contains('&') {
        unescape_once(&once)
    } else {
        once
    }
}

fn unescape_once(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    if let Some(ch) =
                        u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
                    {
                        out.push(ch);
                    }
                }
                _ if entity.starts_with('#') => {
                    if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn get_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut search = attrs;
    while let Some(pos) = search.find(name) {
        let before_ok = pos == 0
            || search.as_bytes()[pos - 1].is_ascii_whitespace()
            || search.as_bytes()[pos - 1] == b':';
        let after = &search[pos + name.len()..];
        let trimmed = after.trim_start();
        if before_ok && trimmed.starts_with('=') {
            let val_part = trimmed[1..].trim_start();
            let quote = val_part.as_bytes().first().copied()?;
            if quote == b'"' || quote == b'\'' {
                let inner = &val_part[1..];
                let end = inner.find(quote as char)?;
                return Some(&inner[..end]);
            }
        }
        search = &search[pos + name.len()..];
    }
    None
}

fn strip_all_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    unescape_xml(&out)
}

/// Finds the matching `</span>` for a `<span ...>` starting right after its opening `>`.
fn find_matching_span_end(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = 0usize;
    while idx < s.len() {
        let next_lt = s[idx..].find('<')?;
        let pos = idx + next_lt;
        let rest = &s[pos..];
        if rest.starts_with("</span") {
            let gt = rest.find('>')?;
            depth -= 1;
            if depth == 0 {
                return Some(pos);
            }
            idx = pos + gt + 1;
        } else if rest.starts_with("<span") {
            let gt = rest.find('>')?;
            let is_self_closing = rest[..gt].trim_end().ends_with('/');
            if !is_self_closing {
                depth += 1;
            }
            idx = pos + gt + 1;
        } else if let Some(gt) = rest.find('>') {
            idx = pos + gt + 1;
        } else {
            break;
        }
    }
    None
}

fn parse_p_inner(inner: &str, p_begin: i64, p_end: i64) -> Option<LyricLine> {
    let mut text = String::new();
    let mut words: Vec<LyricWord> = Vec::new();
    let mut roman_text: Option<String> = None;
    let mut background = None;

    let mut idx = 0usize;
    while idx < inner.len() {
        let Some(rel_lt) = inner[idx..].find('<') else {
            let tail = unescape_xml(&inner[idx..]);
            if !tail.trim().is_empty() {
                text.push_str(&tail);
            } else if !tail.is_empty() && !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
            break;
        };

        let lt_pos = idx + rel_lt;
        if lt_pos > idx {
            let between = unescape_xml(&inner[idx..lt_pos]);
            if !between.trim().is_empty() {
                text.push_str(&between);
            } else if between.contains(' ') && !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
        }

        let rest = &inner[lt_pos..];
        let Some(gt_rel) = rest.find('>') else {
            break;
        };
        let tag_header = &rest[1..gt_rel];
        let after_open = lt_pos + gt_rel + 1;

        if tag_header.starts_with("span")
            && tag_header
                .as_bytes()
                .get(4)
                .is_none_or(|b| b.is_ascii_whitespace() || *b == b'/')
        {
            let is_self_closing = tag_header.trim_end().ends_with('/');
            let attrs = &tag_header[4..];
            let role = get_attr(attrs, "role");

            let (span_inner, next_idx) = if is_self_closing {
                ("", after_open)
            } else if let Some(close_rel) = find_matching_span_end(&inner[after_open..]) {
                let close_start = after_open + close_rel;
                let close_gt = inner[close_start..]
                    .find('>')
                    .map(|g| close_start + g + 1)
                    .unwrap_or(inner.len());
                (&inner[after_open..close_start], close_gt)
            } else {
                ("", inner.len())
            };

            match role {
                Some("x-roman") => {
                    let clean_rom = strip_all_tags(span_inner)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !clean_rom.is_empty() {
                        roman_text = Some(clean_rom);
                    }
                }
                Some("x-translation") => {}
                Some("x-bg") => {
                    let b = get_attr(attrs, "begin").and_then(parse_ttml_time);
                    let e = get_attr(attrs, "end").and_then(parse_ttml_time);
                    background = parse_p_inner(span_inner, b.unwrap_or(p_begin), e.unwrap_or(p_end))
                        .map(Box::new);
                }
                _ => {
                    let word_txt = strip_all_tags(span_inner);
                    if !word_txt.is_empty() {
                        let b = get_attr(attrs, "begin").and_then(parse_ttml_time);
                        let e = get_attr(attrs, "end").and_then(parse_ttml_time);
                        let utf16_start = text.encode_utf16().count() as u32;
                        let utf16_len = word_txt.encode_utf16().count() as u32;
                        text.push_str(&word_txt);
                        if let (Some(ws), Some(we)) = (b, e) {
                            words.push(LyricWord {
                                text: word_txt,
                                start_ms: ws,
                                end_ms: we.max(ws + 40),
                                utf16_start,
                                utf16_len,
                            });
                        }
                    }
                }
            }

            idx = next_idx;
        } else {
            idx = after_open;
        }
    }

    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return None;
    }

    let leading = &text[..text.len() - text.trim_start().len()];
    let leading_utf16 = leading.encode_utf16().count() as u32;
    let start_ms = words.first().map(|w| w.start_ms).unwrap_or(p_begin);
    let end_ms = words
        .last()
        .map(|w| w.end_ms)
        .unwrap_or(p_end)
        .max(start_ms + 200);

    if leading_utf16 > 0 {
        for w in &mut words {
            w.utf16_start = w.utf16_start.saturating_sub(leading_utf16);
        }
    }

    let romanized_words = roman_text
        .as_deref()
        .map(|r| map_text_to_syllable_curve(r, &words, end_ms))
        .unwrap_or_default();

    Some(LyricLine {
        start_ms,
        end_ms,
        text: trimmed,
        words,
        romanized_text: roman_text,
        romanized_words,
        background,
    })
}

/// Parses an AMLL TTML document into syllable-timed `LyricLine`s with optional `x-roman`.
pub fn parse_ttml(xml: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut idx = 0usize;

    while let Some(rel) = xml[idx..].find("<p") {
        let p_start = idx + rel;
        let after_p = p_start + 2;
        if !xml
            .as_bytes()
            .get(after_p)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
        {
            idx = after_p;
            continue;
        }

        let Some(gt_rel) = xml[p_start..].find('>') else {
            break;
        };
        let header = &xml[after_p..p_start + gt_rel];
        let body_start = p_start + gt_rel + 1;
        let Some(close_rel) = xml[body_start..].find("</p>") else {
            break;
        };
        let body = &xml[body_start..body_start + close_rel];
        idx = body_start + close_rel + 4;

        let p_begin = get_attr(header, "begin").and_then(parse_ttml_time);
        let p_end = get_attr(header, "end").and_then(parse_ttml_time);
        let Some(begin_ms) = p_begin else {
            continue;
        };
        let end_ms = p_end.unwrap_or(begin_ms + 4000);

        if let Some(line) = parse_p_inner(body, begin_ms, end_ms) {
            lines.push(line);
        }
    }

    lines.sort_by_key(|l| l.start_ms);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_amll_ttml_syllables_and_x_roman() {
        let sample = r#"<?xml version="1.0" encoding="utf-8"?>
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body>
            <div>
              <p begin="00:10.000" end="00:14.000" ttm:agent="v1">
                <span begin="00:10.000" end="00:10.500">夜</span><span begin="00:10.500" end="00:11.000">空</span><span begin="00:11.000" end="00:12.500">を</span><span begin="00:12.500" end="00:14.000">見上げて</span>
                <span ttm:role="x-roman" xml:lang="ja-Latn">Yozora o miagete</span>
                <span ttm:role="x-translation" xml:lang="zh-CN">仰望夜空</span>
              </p>
              <p begin="00:15.000" end="00:18.000">
                <span ttm:role="x-bg"><span begin="00:15.500" end="00:16.000">(yeah)</span></span><span begin="00:15.000" end="00:16.000">Rock</span> <span begin="00:16.000" end="00:18.000">&amp; Roll</span>
              </p>
            </div>
          </body>
        </tt>"#;

        let lines = parse_ttml(sample);
        assert_eq!(lines.len(), 2);

        assert_eq!(lines[0].text, "夜空を見上げて");
        assert_eq!(lines[0].words.len(), 4);
        assert_eq!(lines[0].words[0].start_ms, 10_000);
        assert_eq!(lines[0].words[0].end_ms, 10_500);
        assert_eq!(lines[0].words[3].start_ms, 12_500);
        assert_eq!(lines[0].words[3].end_ms, 14_000);
        assert_eq!(lines[0].romanized_text.as_deref(), Some("Yozora o miagete"));
        assert_eq!(lines[0].romanized_words.len(), 3);

        assert_eq!(lines[1].text, "Rock & Roll");
        assert_eq!(lines[1].words.len(), 2);
        assert_eq!(lines[1].words[1].text, "& Roll");
        assert_eq!(lines[1].background.as_ref().unwrap().words[0].start_ms, 15_500);
    }

    #[test]
    fn word_offsets_skip_multibyte_leading_space_in_utf16_units() {
        // U+3000 is 3 bytes but 1 UTF-16 unit.
        let sample = "<p begin=\"00:01.000\" end=\"00:03.000\">\
            <span begin=\"00:01.000\" end=\"00:02.000\">\u{3000}夜</span>\
            <span begin=\"00:02.000\" end=\"00:03.000\">空</span></p>";
        let lines = parse_ttml(sample);
        assert_eq!(lines[0].text, "夜空");
        assert_eq!(lines[0].words[1].utf16_start, 1);
        assert_eq!(lines[0].words[1].utf16_len, 1);
    }
}
