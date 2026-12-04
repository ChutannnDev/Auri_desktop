use crate::domain::{RomanizerPort, SongLanguage};
use pinyin::ToPinyin;

const KR_INITIALS: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];
const KR_MEDIALS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];
const KR_FINALS: [&str; 28] = [
    "", "k", "k", "ks", "n", "nj", "nh", "t", "l", "lk", "lm", "lb", "ls", "lt", "lp", "lh", "m",
    "p", "ps", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];

pub fn romanize_korean(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let idx = (code - 0xAC00) as usize;
            let initial = idx / 588;
            let medial = (idx % 588) / 28;
            let final_idx = idx % 28;
            out.push_str(KR_INITIALS[initial]);
            out.push_str(KR_MEDIALS[medial]);
            out.push_str(KR_FINALS[final_idx]);
        } else {
            out.push(ch);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn romanize_chinese(text: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut non_zh = String::new();

    for ch in text.chars() {
        if let Some(py) = ch.to_pinyin() {
            if !non_zh.trim().is_empty() {
                parts.push(non_zh.trim().to_string());
                non_zh.clear();
            }
            parts.push(py.plain().to_string());
        } else if ch.is_whitespace() {
            if !non_zh.trim().is_empty() {
                parts.push(non_zh.trim().to_string());
                non_zh.clear();
            }
        } else {
            non_zh.push(ch);
        }
    }
    if !non_zh.trim().is_empty() {
        parts.push(non_zh.trim().to_string());
    }

    parts.join(" ")
}

pub fn romanize_japanese(text: &str) -> String {
    let converted = kakasi::convert(text);
    converted
        .romaji
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct OfflineRomanizerAdapter;

impl OfflineRomanizerAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl RomanizerPort for OfflineRomanizerAdapter {
    fn romanize(&self, text: &str, lang: SongLanguage) -> Option<String> {
        let trimmed = text.trim();
        if trimmed.is_empty() || lang == SongLanguage::Other {
            return None;
        }
        let result = match lang {
            SongLanguage::Ko => romanize_korean(trimmed),
            SongLanguage::Zh => romanize_chinese(trimmed),
            SongLanguage::Ja => romanize_japanese(trimmed),
            SongLanguage::Other => return None,
        };
        let cleaned = result.trim();
        if cleaned.is_empty() || cleaned == trimmed {
            None
        } else {
            Some(cleaned.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn romanizes_ko_zh_ja() {
        assert_eq!(romanize_korean("안녕하세요 사랑해"), "annyeonghaseyo saranghae");
        assert_eq!(romanize_chinese("你好世界"), "ni hao shi jie");
        let ja = romanize_japanese("君の名は");
        assert!(!ja.is_empty() && ja.is_ascii());
    }
}
