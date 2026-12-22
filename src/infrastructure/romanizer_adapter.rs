use crate::domain::{RomanizerPort, SongLanguage};
use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use pinyin::ToPinyin;
use std::borrow::Cow;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Korean (Revised Romanization with phonological assimilation)

const KR_INITIALS: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];
const KR_MEDIALS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];
/// Standard coda pronunciations at syllable/word end (neutralized & double-final reduced).
const KR_FINALS: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p",
    "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];

#[derive(Clone, Copy)]
struct HangulSyllable {
    init: usize,
    med: usize,
    fin: usize,
    /// True when initial ㄹ (5) should be pronounced "l" (after final ㄹ/ㄴ liquidization).
    init_as_l: bool,
}

fn decompose_hangul(ch: char) -> Option<HangulSyllable> {
    let code = ch as u32;
    if !(0xAC00..=0xD7A3).contains(&code) {
        return None;
    }
    let idx = (code - 0xAC00) as usize;
    Some(HangulSyllable {
        init: idx / 588,
        med: (idx % 588) / 28,
        fin: idx % 28,
        init_as_l: false,
    })
}

fn render_syllable(s: HangulSyllable) -> String {
    let mut out = String::with_capacity(8);
    if s.init == 5 && s.init_as_l {
        out.push('l');
    } else {
        out.push_str(KR_INITIALS[s.init]);
    }
    out.push_str(KR_MEDIALS[s.med]);
    out.push_str(KR_FINALS[s.fin]);
    out
}

/// Applies Korean phonological assimilation rules between consecutive Hangul syllables
/// within the same word (liaison, palatalization, aspiration, nasalization, liquidization).
fn assimilate_korean_word(syls: &mut [HangulSyllable]) {
    for i in 0..syls.len().saturating_sub(1) {
        let fin = syls[i].fin;
        if fin == 0 {
            continue;
        }
        let next_init = syls[i + 1].init;
        let next_med = syls[i + 1].med;

        // Liaison (연음) & palatalization (구개음화) before silent ㅇ (11)
        if next_init == 11 {
            match fin {
                // ㅎ drops before vowel (좋아 -> joa)
                27 => syls[i].fin = 0,
                // ㄶ -> ㄴ liaises (많아 -> mana, 괜찮아 -> gwaenchana)
                6 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 2;
                }
                // ㅀ -> ㄹ liaises (싫어 -> sireo, 잃어 -> ireo)
                15 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 5;
                }
                // Palatalization: ㄷ+이 -> 지 (굳이 -> guji), ㅌ+이 -> 치 (같이 -> gachi)
                7 if next_med == 20 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 12;
                }
                25 if next_med == 20 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 14;
                }
                // ㅇ never liaises (사랑은 -> sarangeun)
                21 => {}
                // Single finals move to next onset
                1 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 0;
                }
                2 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 1;
                }
                4 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 2;
                }
                7 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 3;
                }
                8 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 5;
                }
                16 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 6;
                }
                17 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 7;
                }
                19 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 9;
                }
                20 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 10;
                }
                22 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 12;
                }
                23 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 14;
                }
                24 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 15;
                }
                25 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 16;
                }
                26 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 17;
                }
                // Double finals split across liaison
                3 => {
                    syls[i].fin = 1;
                    syls[i + 1].init = 9;
                }
                5 => {
                    syls[i].fin = 4;
                    syls[i + 1].init = 12;
                }
                9 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 0;
                }
                10 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 6;
                }
                11 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 7;
                }
                12 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 9;
                }
                13 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 16;
                }
                14 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 17;
                }
                18 => {
                    // 없어 -> eopseo
                    syls[i].fin = 17;
                    syls[i + 1].init = 9;
                }
                _ => {}
            }
            continue;
        }

        // Aspiration (거센소리되기): ㅎ/ㄶ/ㅀ + ㄱ/ㄷ/ㅂ/ㅈ -> ㅋ/ㅌ/ㅍ/ㅊ
        if matches!(fin, 27 | 6 | 15) && matches!(next_init, 0 | 3 | 7 | 12) {
            syls[i].fin = match fin {
                6 => 4,
                15 => 8,
                _ => 0,
            };
            syls[i + 1].init = match next_init {
                0 => 15,
                3 => 16,
                7 => 17,
                12 => 14,
                _ => next_init,
            };
            continue;
        }

        // Aspiration: ㄱ/ㄷ/ㅂ/ㅈ/... + ㅎ -> ㅋ/ㅌ/ㅍ/ㅊ
        if next_init == 18 {
            match fin {
                1 | 2 | 24 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 15;
                    continue;
                }
                7 | 19 | 20 | 25 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 16;
                    continue;
                }
                17 | 26 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 17;
                    continue;
                }
                22 | 23 => {
                    syls[i].fin = 0;
                    syls[i + 1].init = 14;
                    continue;
                }
                9 => {
                    syls[i].fin = 8;
                    syls[i + 1].init = 15;
                    continue;
                }
                5 => {
                    syls[i].fin = 4;
                    syls[i + 1].init = 14;
                    continue;
                }
                _ => {}
            }
        }

        // Double-final coda reduction before consonants
        let reduced_fin = match fin {
            3 => 1,
            5 | 6 => 4,
            9 => {
                if next_init == 0 {
                    8
                } else {
                    1
                }
            }
            10 => 16,
            11..=13 | 15 => 8,
            14 | 18 => 17,
            other => other,
        };
        syls[i].fin = reduced_fin;

        // Nasalization (비음화)
        if matches!(next_init, 2 | 6) {
            match reduced_fin {
                1 | 2 | 24 => {
                    syls[i].fin = 21; // ng (먹는 -> meongneun)
                    continue;
                }
                17 | 26 => {
                    syls[i].fin = 16; // m (합니다 -> hamnida, 없는 -> eomneun)
                    continue;
                }
                7 | 19 | 20 | 22 | 23 | 25 | 27 => {
                    syls[i].fin = 4; // n (있는 -> inneun, 빛나 -> binna)
                    continue;
                }
                _ => {}
            }
        }

        // Nasalization of ㄹ after ㅁ/ㅇ/ㄱ/ㅂ
        if next_init == 5 {
            match reduced_fin {
                16 | 21 => {
                    syls[i + 1].init = 2; // 종로 -> jongno, 심리 -> simni
                    continue;
                }
                1 | 2 | 24 => {
                    syls[i].fin = 21;
                    syls[i + 1].init = 2; // 국립 -> gungnip
                    continue;
                }
                17 | 26 => {
                    syls[i].fin = 16;
                    syls[i + 1].init = 2; // 협력 -> hyeomnyeok
                    continue;
                }
                _ => {}
            }
        }

        // Liquidization (유음화) & ㄹ+ㄹ -> ll
        if reduced_fin == 4 && next_init == 5 {
            syls[i].fin = 8; // 원래 -> wollae, 연락 -> yeollak
            syls[i + 1].init_as_l = true;
        } else if reduced_fin == 8 && next_init == 2 {
            syls[i + 1].init = 5; // 일년 -> illyeon
            syls[i + 1].init_as_l = true;
        } else if reduced_fin == 8 && next_init == 5 {
            syls[i + 1].init_as_l = true; // 몰라 -> molla, 달려 -> dallyeo
        }
    }
}

pub fn romanize_korean(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        if decompose_hangul(chars[i]).is_some() {
            let mut syls = Vec::new();
            while i < chars.len() {
                if let Some(s) = decompose_hangul(chars[i]) {
                    syls.push(s);
                    i += 1;
                } else {
                    break;
                }
            }
            assimilate_korean_word(&mut syls);
            for s in syls {
                out.push_str(&render_syllable(s));
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Romanizes Korean word/syllable pieces while preserving cross-piece phonological
/// assimilation within each space-delimited word.
fn romanize_korean_pieces(pieces: &[(&str, bool)]) -> Option<Vec<String>> {
    // Group pieces into runs separated by spaces or non-Hangul boundaries.
    let mut out: Vec<String> = vec![String::new(); pieces.len()];
    let mut any_changed = false;

    let mut group_start = 0;
    while group_start < pieces.len() {
        let mut group_end = group_start + 1;
        while group_end < pieces.len() && !pieces[group_end].1 {
            group_end += 1;
        }

        // Collect all Hangul syllables in this word group along with which piece owns each.
        let mut group_syls: Vec<(usize, HangulSyllable)> = Vec::new();
        let mut piece_tokens: Vec<Vec<Result<usize, char>>> = Vec::with_capacity(group_end - group_start);

        for (offset, (raw, _)) in pieces[group_start..group_end].iter().enumerate() {
            let mut toks = Vec::new();
            for ch in raw.trim().chars() {
                if let Some(s) = decompose_hangul(ch) {
                    let idx = group_syls.len();
                    group_syls.push((offset, s));
                    toks.push(Ok(idx));
                    any_changed = true;
                } else {
                    toks.push(Err(ch));
                }
            }
            piece_tokens.push(toks);
        }

        if !group_syls.is_empty() {
            let mut raw_syls: Vec<HangulSyllable> = group_syls.iter().map(|(_, s)| *s).collect();
            // Assimilate only across contiguous Hangul characters (not across embedded punctuation).
            // Since a Hangul word rarely mixes punctuation inside, run assimilation per contiguous span.
            assimilate_korean_word(&mut raw_syls);

            for (offset, toks) in piece_tokens.into_iter().enumerate() {
                let mut rendered = String::new();
                for tok in toks {
                    match tok {
                        Ok(idx) => rendered.push_str(&render_syllable(raw_syls[idx])),
                        Err(ch) => rendered.push(ch),
                    }
                }
                out[group_start + offset] = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
            }
        } else {
            for (offset, (raw, _)) in pieces[group_start..group_end].iter().enumerate() {
                out[group_start + offset] = raw.trim().to_string();
            }
        }

        group_start = group_end;
    }

    any_changed.then_some(out)
}

// Chinese (Pinyin with lyric polyphone disambiguation)

/// Multi-character Chinese lyric words where single-char `to_pinyin()` often picks
/// the wrong polyphone reading. Ordered longest-match-first at lookup time.
const ZH_POLYPHONE_WORDS: &[(&str, &[&str])] = &[
    // 3-char words
    ("为什么", &["wei", "shen", "me"]),
    ("没关系", &["mei", "guan", "xi"]),
    ("忘不了", &["wang", "bu", "liao"]),
    ("受不了", &["shou", "bu", "liao"]),
    ("舍不得", &["she", "bu", "de"]),
    ("数不清", &["shu", "bu", "qing"]),
    ("藏起来", &["cang", "qi", "lai"]),
    ("慢慢地", &["man", "man", "de"]),
    ("轻轻地", &["qing", "qing", "de"]),
    ("静静地", &["jing", "jing", "de"]),
    // 2-char words
    ("音乐", &["yin", "yue"]),
    ("快乐", &["kuai", "le"]),
    ("什么", &["shen", "me"]),
    ("怎么", &["zen", "me"]),
    ("那么", &["na", "me"]),
    ("这么", &["zhe", "me"]),
    ("感觉", &["gan", "jue"]),
    ("觉得", &["jue", "de"]),
    ("睡觉", &["shui", "jiao"]),
    ("没有", &["mei", "you"]),
    ("还是", &["hai", "shi"]),
    ("还有", &["hai", "you"]),
    ("还要", &["hai", "yao"]),
    ("还在", &["hai", "zai"]),
    ("还没", &["hai", "mei"]),
    ("归还", &["gui", "huan"]),
    ("偿还", &["chang", "huan"]),
    ("长大", &["zhang", "da"]),
    ("成长", &["cheng", "zhang"]),
    ("漫长", &["man", "chang"]),
    ("重要", &["zhong", "yao"]),
    ("重新", &["chong", "xin"]),
    ("重复", &["chong", "fu"]),
    ("重逢", &["chong", "feng"]),
    ("因为", &["yin", "wei"]),
    ("为了", &["wei", "le"]),
    ("以为", &["yi", "wei"]),
    ("成为", &["cheng", "wei"]),
    ("不行", &["bu", "xing"]),
    ("银行", &["yin", "hang"]),
    ("头发", &["tou", "fa"]),
    ("白发", &["bai", "fa"]),
    ("长发", &["chang", "fa"]),
    ("应该", &["ying", "gai"]),
    ("答应", &["da", "ying"]),
    ("了解", &["liao", "jie"]),
    ("地方", &["di", "fang"]),
    ("地球", &["di", "qiu"]),
    ("大地", &["da", "di"]),
    ("记得", &["ji", "de"]),
    ("值得", &["zhi", "de"]),
    ("懂得", &["dong", "de"]),
    ("变得", &["bian", "de"]),
    ("都是", &["dou", "shi"]),
    ("都有", &["dou", "you"]),
    ("都会", &["dou", "hui"]),
    ("全都", &["quan", "dou"]),
    ("都市", &["du", "shi"]),
    ("曾经", &["ceng", "jing"]),
    ("难过", &["nan", "guo"]),
    ("干嘛", &["gan", "ma"]),
    ("干净", &["gan", "jing"]),
    ("假装", &["jia", "zhuang"]),
    ("放假", &["fang", "jia"]),
    ("转身", &["zhuan", "shen"]),
    ("转动", &["zhuan", "dong"]),
    ("旋转", &["xuan", "zhuan"]),
    ("数字", &["shu", "zi"]),
    ("朝阳", &["zhao", "yang"]),
    ("朝着", &["chao", "zhe"]),
    ("降落", &["jiang", "luo"]),
    ("投降", &["tou", "xiang"]),
    ("背影", &["bei", "ying"]),
    ("背后", &["bei", "hou"]),
    ("背包", &["bei", "bao"]),
    ("倔强", &["jue", "jiang"]),
    ("勉强", &["mian", "qiang"]),
    ("便宜", &["pian", "yi"]),
    ("方便", &["fang", "bian"]),
    ("相处", &["xiang", "chu"]),
    ("相信", &["xiang", "xin"]),
    ("模样", &["mu", "yang"]),
    ("模糊", &["mo", "hu"]),
    ("仿佛", &["fang", "fu"]),
    ("几乎", &["ji", "hu"]),
    ("几个", &["ji", "ge"]),
    ("奇迹", &["qi", "ji"]),
    ("奇怪", &["qi", "guai"]),
    ("弹琴", &["tan", "qin"]),
    ("子弹", &["zi", "dan"]),
    ("宝藏", &["bao", "zang"]),
    ("隐藏", &["yin", "cang"]),
    ("看着", &["kan", "zhe"]),
    ("笑着", &["xiao", "zhe"]),
    ("听着", &["ting", "zhe"]),
    ("想着", &["xiang", "zhe"]),
    ("等着", &["deng", "zhe"]),
    ("抱着", &["bao", "zhe"]),
    ("牵着", &["qian", "zhe"]),
    ("睡着", &["shui", "zhao"]),
];

/// Default single-character pinyin overrides for common lyric characters where
/// `pinyin` crate's primary entry is a less common reading.
fn zh_char_pinyin(ch: char) -> Option<&'static str> {
    match ch {
        '了' => Some("le"),
        '的' => Some("de"),
        '着' => Some("zhe"),
        '得' => Some("de"),
        '没' => Some("mei"),
        '还' => Some("hai"),
        '都' => Some("dou"),
        '只' => Some("zhi"),
        '觉' => Some("jue"),
        '长' => Some("chang"),
        '乐' => Some("le"),
        '行' => Some("xing"),
        '重' => Some("zhong"),
        '为' => Some("wei"),
        '什' => Some("shen"),
        '么' => Some("me"),
        '啊' => Some("a"),
        '嗯' => Some("en"),
        '吗' => Some("ma"),
        '呢' => Some("ne"),
        '吧' => Some("ba"),
        '呀' => Some("ya"),
        '哦' => Some("o"),
        '哈' => Some("ha"),
        '啦' => Some("la"),
        _ => ch.to_pinyin().map(|p| p.plain()),
    }
}

/// Maps each character in `chars` to `Some(pinyin)` if it is a Chinese character,
/// using longest-match multi-char polyphone words before single-char fallback.
fn map_chinese_chars(chars: &[char]) -> Vec<Option<&'static str>> {
    let mut mapped: Vec<Option<&'static str>> = vec![None; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        let mut matched_len = 0;
        let rem = &chars[i..];
        for &(word, readings) in ZH_POLYPHONE_WORDS {
            let len = readings.len();
            if len <= rem.len()
                && rem.iter().copied().zip(word.chars()).all(|(a, b)| a == b)
            {
                for (k, &r) in readings.iter().enumerate() {
                    mapped[i + k] = Some(r);
                }
                matched_len = len;
                break;
            }
        }
        if matched_len > 0 {
            i += matched_len;
        } else {
            mapped[i] = zh_char_pinyin(chars[i]);
            i += 1;
        }
    }
    mapped
}

pub fn romanize_chinese(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mapped = map_chinese_chars(&chars);
    let mut parts: Vec<String> = Vec::new();
    let mut non_zh = String::new();

    for (ch, py) in chars.into_iter().zip(mapped) {
        if let Some(py) = py {
            if !non_zh.trim().is_empty() {
                parts.push(non_zh.trim().to_string());
                non_zh.clear();
            }
            parts.push(py.to_string());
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

/// Romanizes Chinese per-syllable pieces while matching polyphone words across adjacent pieces.
fn romanize_chinese_pieces(pieces: &[(&str, bool)]) -> Option<Vec<String>> {
    let mut all_chars: Vec<char> = Vec::new();
    let mut ranges: Vec<(usize, usize)> = Vec::with_capacity(pieces.len());
    for (p, _) in pieces {
        let start = all_chars.len();
        all_chars.extend(p.trim().chars());
        ranges.push((start, all_chars.len()));
    }
    let mapped = map_chinese_chars(&all_chars);
    let any_changed = mapped.iter().any(|m| m.is_some());
    if !any_changed {
        return None;
    }

    let mut out = Vec::with_capacity(pieces.len());
    for (start, end) in ranges {
        let mut parts: Vec<String> = Vec::new();
        let mut non_zh = String::new();
        for idx in start..end {
            let ch = all_chars[idx];
            if let Some(py) = mapped[idx] {
                if !non_zh.trim().is_empty() {
                    parts.push(non_zh.trim().to_string());
                    non_zh.clear();
                }
                parts.push(py.to_string());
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
        out.push(parts.join(" "));
    }
    Some(out)
}

// Japanese (Lindera MeCab + on-demand IPADIC -> Hepburn Romaji)

const IPADIC_URL: &str =
    "https://github.com/lindera/lindera/releases/download/v7.4.2/lindera-ipadic-7.4.2.zip";
const IPADIC_DIR_NAME: &str = "ipadic-7.4.2";
const IPADIC_MAX_ZIP_BYTES: usize = 32 * 1024 * 1024;
const IPADIC_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

fn ipadic_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Auri").join("dict").join(IPADIC_DIR_NAME)
}

fn ipadic_ready(dir: &Path) -> bool {
    dir.join("dict.trie").is_file()
        && dir.join("char_def.bin").is_file()
        && dir.join("metadata.json").is_file()
}

/// Extracts stored (method 0) or deflate-compressed (method 8) files from a ZIP archive
/// into `out_dir` using only filenames (flat extraction, preventing path traversal).
fn extract_zip_flat(zip_bytes: &[u8], out_dir: &Path) -> Result<(), String> {
    // Locate End of Central Directory (PK\x05\x06) scanning backwards from the end.
    let min_eocd = zip_bytes.len().saturating_sub(65_557);
    let eocd_pos = (min_eocd..=zip_bytes.len().saturating_sub(22))
        .rev()
        .find(|&p| &zip_bytes[p..p + 4] == b"PK\x05\x06")
        .ok_or_else(|| "invalid zip: EOCD not found".to_string())?;

    let read_u16 = |o: usize| u16::from_le_bytes([zip_bytes[o], zip_bytes[o + 1]]);
    let read_u32 = |o: usize| {
        u32::from_le_bytes([
            zip_bytes[o],
            zip_bytes[o + 1],
            zip_bytes[o + 2],
            zip_bytes[o + 3],
        ])
    };

    let cd_entries = read_u16(eocd_pos + 10) as usize;
    let mut cd_off = read_u32(eocd_pos + 16) as usize;

    for _ in 0..cd_entries {
        if cd_off + 46 > zip_bytes.len() || &zip_bytes[cd_off..cd_off + 4] != b"PK\x01\x02" {
            return Err("invalid zip: bad central directory entry".to_string());
        }
        let method = read_u16(cd_off + 10);
        let comp_size = read_u32(cd_off + 20) as usize;
        let name_len = read_u16(cd_off + 28) as usize;
        let extra_len = read_u16(cd_off + 30) as usize;
        let comment_len = read_u16(cd_off + 32) as usize;
        let local_off = read_u32(cd_off + 42) as usize;

        let name_end = cd_off + 46 + name_len;
        if name_end > zip_bytes.len() {
            return Err("invalid zip: truncated filename".to_string());
        }
        let entry_name = String::from_utf8_lossy(&zip_bytes[cd_off + 46..name_end]);
        cd_off = name_end + extra_len + comment_len;

        if entry_name.ends_with('/') || entry_name.ends_with('\\') {
            continue;
        }
        let Some(file_name) = Path::new(entry_name.as_ref()).file_name() else {
            continue;
        };

        if local_off + 30 > zip_bytes.len() || &zip_bytes[local_off..local_off + 4] != b"PK\x03\x04" {
            return Err("invalid zip: bad local header".to_string());
        }
        let lh_name_len = read_u16(local_off + 26) as usize;
        let lh_extra_len = read_u16(local_off + 28) as usize;
        let data_start = local_off + 30 + lh_name_len + lh_extra_len;
        let data_end = data_start + comp_size;
        if data_end > zip_bytes.len() {
            return Err("invalid zip: truncated entry data".to_string());
        }
        let raw = &zip_bytes[data_start..data_end];
        let content = match method {
            0 => raw.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(raw)
                .map_err(|e| format!("zip inflate failed: {e:?}"))?,
            other => return Err(format!("unsupported zip compression method: {other}")),
        };
        std::fs::write(out_dir.join(file_name), content)
            .map_err(|e| format!("write dict file failed: {e}"))?;
    }
    Ok(())
}

fn download_and_extract_ipadic(dir: &Path) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(60))
        .user_agent("Auri/1.1")
        .build();
    let resp = agent
        .get(IPADIC_URL)
        .call()
        .map_err(|e| format!("IPADIC download failed: {e}"))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take((IPADIC_MAX_ZIP_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("IPADIC read failed: {e}"))?;
    if bytes.is_empty() || bytes.len() > IPADIC_MAX_ZIP_BYTES {
        return Err("IPADIC archive size invalid".to_string());
    }

    let tmp_dir = dir.with_extension("tmp");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("create tmp dir failed: {e}"))?;

    if let Err(err) = extract_zip_flat(&bytes, &tmp_dir) {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(err);
    }

    if !ipadic_ready(&tmp_dir) {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err("IPADIC archive missing required dictionary files".to_string());
    }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&tmp_dir, dir).map_err(|e| format!("finalize dict dir failed: {e}"))?;
    Ok(())
}

struct JaSegmenterCache {
    seg: Option<Arc<Segmenter>>,
    last_failed: Option<Instant>,
}

fn ja_segmenter() -> Option<Arc<Segmenter>> {
    static CACHE: Mutex<JaSegmenterCache> = Mutex::new(JaSegmenterCache {
        seg: None,
        last_failed: None,
    });
    let mut guard = CACHE.lock().ok()?;
    if let Some(seg) = &guard.seg {
        return Some(Arc::clone(seg));
    }
    if guard
        .last_failed
        .is_some_and(|t| t.elapsed() < IPADIC_RETRY_COOLDOWN)
    {
        return None;
    }

    let dir = ipadic_dir();
    if !ipadic_ready(&dir) {
        if let Err(err) = download_and_extract_ipadic(&dir) {
            crate::infrastructure::error_log::log_error(&err);
            guard.last_failed = Some(Instant::now());
            return None;
        }
    }

    match dir.to_str().and_then(|p| load_dictionary(p).ok()) {
        Some(dict) => {
            let seg = Arc::new(Segmenter::new(Mode::Normal, dict, None));
            guard.seg = Some(Arc::clone(&seg));
            guard.last_failed = None;
            Some(seg)
        }
        None => {
            guard.last_failed = Some(Instant::now());
            None
        }
    }
}

fn hiragana_to_katakana(s: &str) -> String {
    s.chars()
        .map(|c| {
            let code = c as u32;
            if (0x3041..=0x3096).contains(&code) {
                char::from_u32(code + 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn kana_pair_romaji(a: char, b: char) -> Option<&'static str> {
    match (a, b) {
        ('キ', 'ャ') => Some("kya"),
        ('キ', 'ュ') => Some("kyu"),
        ('キ', 'ョ') => Some("kyo"),
        ('ギ', 'ャ') => Some("gya"),
        ('ギ', 'ュ') => Some("gyu"),
        ('ギ', 'ョ') => Some("gyo"),
        ('シ', 'ャ') => Some("sha"),
        ('シ', 'ュ') => Some("shu"),
        ('シ', 'ェ') => Some("she"),
        ('シ', 'ョ') => Some("sho"),
        ('ジ', 'ャ') => Some("ja"),
        ('ジ', 'ュ') => Some("ju"),
        ('ジ', 'ェ') => Some("je"),
        ('ジ', 'ョ') => Some("jo"),
        ('チ', 'ャ') => Some("cha"),
        ('チ', 'ュ') => Some("chu"),
        ('チ', 'ェ') => Some("che"),
        ('チ', 'ョ') => Some("cho"),
        ('ヂ', 'ャ') => Some("ja"),
        ('ヂ', 'ュ') => Some("ju"),
        ('ヂ', 'ョ') => Some("jo"),
        ('ニ', 'ャ') => Some("nya"),
        ('ニ', 'ュ') => Some("nyu"),
        ('ニ', 'ョ') => Some("nyo"),
        ('ヒ', 'ャ') => Some("hya"),
        ('ヒ', 'ュ') => Some("hyu"),
        ('ヒ', 'ョ') => Some("hyo"),
        ('ビ', 'ャ') => Some("bya"),
        ('ビ', 'ュ') => Some("byu"),
        ('ビ', 'ョ') => Some("byo"),
        ('ピ', 'ャ') => Some("pya"),
        ('ピ', 'ュ') => Some("pyu"),
        ('ピ', 'ョ') => Some("pyo"),
        ('ミ', 'ャ') => Some("mya"),
        ('ミ', 'ュ') => Some("myu"),
        ('ミ', 'ョ') => Some("myo"),
        ('リ', 'ャ') => Some("rya"),
        ('リ', 'ュ') => Some("ryu"),
        ('リ', 'ョ') => Some("ryo"),
        ('テ', 'ィ') => Some("ti"),
        ('テ', 'ュ') => Some("tyu"),
        ('デ', 'ィ') => Some("di"),
        ('デ', 'ュ') => Some("dyu"),
        ('ト', 'ゥ') => Some("tu"),
        ('ド', 'ゥ') => Some("du"),
        ('フ', 'ァ') => Some("fa"),
        ('フ', 'ィ') => Some("fi"),
        ('フ', 'ェ') => Some("fe"),
        ('フ', 'ォ') => Some("fo"),
        ('フ', 'ュ') => Some("fyu"),
        ('ウ', 'ィ') => Some("wi"),
        ('ウ', 'ェ') => Some("we"),
        ('ウ', 'ォ') => Some("wo"),
        ('ヴ', 'ァ') => Some("va"),
        ('ヴ', 'ィ') => Some("vi"),
        ('ヴ', 'ェ') => Some("ve"),
        ('ヴ', 'ォ') => Some("vo"),
        ('ツ', 'ァ') => Some("tsa"),
        ('ツ', 'ィ') => Some("tsi"),
        ('ツ', 'ェ') => Some("tse"),
        ('ツ', 'ォ') => Some("tso"),
        _ => None,
    }
}

fn kana_single_romaji(c: char) -> Option<&'static str> {
    match c {
        'ア' | 'ァ' => Some("a"),
        'イ' | 'ィ' => Some("i"),
        'ウ' | 'ゥ' => Some("u"),
        'エ' | 'ェ' => Some("e"),
        'オ' | 'ォ' => Some("o"),
        'カ' | 'ヵ' => Some("ka"),
        'キ' => Some("ki"),
        'ク' => Some("ku"),
        'ケ' | 'ヶ' => Some("ke"),
        'コ' => Some("ko"),
        'ガ' => Some("ga"),
        'ギ' => Some("gi"),
        'グ' => Some("gu"),
        'ゲ' => Some("ge"),
        'ゴ' => Some("go"),
        'サ' => Some("sa"),
        'シ' => Some("shi"),
        'ス' => Some("su"),
        'セ' => Some("se"),
        'ソ' => Some("so"),
        'ザ' => Some("za"),
        'ジ' => Some("ji"),
        'ズ' => Some("zu"),
        'ゼ' => Some("ze"),
        'ゾ' => Some("zo"),
        'タ' => Some("ta"),
        'チ' => Some("chi"),
        'ツ' => Some("tsu"),
        'テ' => Some("te"),
        'ト' => Some("to"),
        'ダ' => Some("da"),
        'ヂ' => Some("ji"),
        'ヅ' => Some("zu"),
        'デ' => Some("de"),
        'ド' => Some("do"),
        'ナ' => Some("na"),
        'ニ' => Some("ni"),
        'ヌ' => Some("nu"),
        'ネ' => Some("ne"),
        'ノ' => Some("no"),
        'ハ' => Some("ha"),
        'ヒ' => Some("hi"),
        'フ' => Some("fu"),
        'ヘ' => Some("he"),
        'ホ' => Some("ho"),
        'バ' => Some("ba"),
        'ビ' => Some("bi"),
        'ブ' => Some("bu"),
        'ベ' => Some("be"),
        'ボ' => Some("bo"),
        'パ' => Some("pa"),
        'ピ' => Some("pi"),
        'プ' => Some("pu"),
        'ペ' => Some("pe"),
        'ポ' => Some("po"),
        'マ' => Some("ma"),
        'ミ' => Some("mi"),
        'ム' => Some("mu"),
        'メ' => Some("me"),
        'モ' => Some("mo"),
        'ヤ' | 'ャ' => Some("ya"),
        'ユ' | 'ュ' => Some("yu"),
        'ヨ' | 'ョ' => Some("yo"),
        'ラ' => Some("ra"),
        'リ' => Some("ri"),
        'ル' => Some("ru"),
        'レ' => Some("re"),
        'ロ' => Some("ro"),
        'ワ' | 'ヮ' => Some("wa"),
        'ヰ' => Some("wi"),
        'ヱ' => Some("we"),
        'ヲ' => Some("o"),
        'ン' => Some("n"),
        'ヴ' => Some("vu"),
        _ => None,
    }
}

/// Converts a Katakana (or mixed) string into clean Hepburn romaji.
fn katakana_to_hepburn(kana: &str) -> String {
    let chars: Vec<char> = kana.chars().collect();
    let mut out = String::with_capacity(kana.len() * 2);
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];

        // Small ッ (sokuon): geminates the initial consonant of the following syllable
        if c == 'ッ' {
            if i + 1 < chars.len() {
                let next_rom = if i + 2 < chars.len() {
                    kana_pair_romaji(chars[i + 1], chars[i + 2])
                        .or_else(|| kana_single_romaji(chars[i + 1]))
                } else {
                    kana_single_romaji(chars[i + 1])
                };
                if let Some(rom) = next_rom {
                    if rom.starts_with("ch") {
                        out.push('t');
                    } else if let Some(first) = rom.chars().next() {
                        if first.is_ascii_alphabetic()
                            && !matches!(first, 'a' | 'i' | 'u' | 'e' | 'o')
                        {
                            out.push(first);
                        }
                    }
                }
            }
            i += 1;
            continue;
        }

        // Long vowel mark ー: repeat the preceding vowel
        if c == 'ー' {
            if let Some(last) = out.chars().last() {
                if matches!(last, 'a' | 'i' | 'u' | 'e' | 'o') {
                    out.push(last);
                }
            }
            i += 1;
            continue;
        }

        // Two-character kana digraph (キャ, シャ, ティ, ファ, ...)
        if i + 1 < chars.len() {
            if let Some(rom) = kana_pair_romaji(c, chars[i + 1]) {
                out.push_str(rom);
                i += 2;
                continue;
            }
        }

        // Single kana character
        if let Some(rom) = kana_single_romaji(c) {
            out.push_str(rom);
            // Insert apostrophe after syllabic ン before vowels or 'y' (e.g. 恋愛 -> ren'ai)
            if c == 'ン' && i + 1 < chars.len() {
                let next_rom = kana_single_romaji(chars[i + 1]);
                if next_rom.is_some_and(|r| {
                    matches!(r.chars().next(), Some('a' | 'i' | 'u' | 'e' | 'o' | 'y'))
                }) {
                    out.push('\'');
                }
            }
            i += 1;
            continue;
        }

        // Keep Latin letters, digits, punctuation as-is
        out.push(c);
        i += 1;
    }

    out
}

/// Whether a token should attach directly to the previous Japanese word
/// (inflectional endings, auxiliary verbs, sokuon continuations, punctuation).
fn should_attach_to_prev(
    prev_kana: &str,
    surface: &str,
    pos: &str,
    sub_pos: &str,
    prev_pos: &str,
) -> bool {
    if prev_kana.is_empty() {
        return false;
    }
    // Never leave a trailing sokuon ッ orphaned from the consonant that follows it!
    if prev_kana.ends_with('ッ') {
        return true;
    }
    // Punctuation attaches cleanly to the preceding word
    if pos == "記号" && matches!(surface, "、" | "。" | "," | "." | "!" | "?" | "！" | "？" | "…" | "・") {
        return true;
    }
    // Verb/adjective inflectional auxiliaries (た, ない, ます, たい, れる, せる, ちゃう, ...)
    if pos == "助動詞" && surface != "だ" && surface != "です" && surface != "じゃ" {
        return true;
    }
    // Conjunctive particle て / で attaches to the preceding verb/adj (笑って, 砕けて)
    if pos == "助詞" && sub_pos == "接続助詞" && matches!(surface, "て" | "で") {
        return true;
    }
    // Non-independent verb/adj suffixes after て/で or verb stem (てる, でる, ちゃう, いく)
    if pos == "動詞" && sub_pos == "非自立" && matches!(surface, "てる" | "てた" | "てるの" | "ちゃう" | "ちゃっ" | "じゃう" | "じゃっ") {
        return true;
    }
    // Suffixes attached to nouns/verbs (たち, ら, さ, み, 君 as suffix)
    if sub_pos == "接尾" && prev_pos != "助詞" && prev_pos != "記号" {
        return true;
    }
    false
}

/// Rare/literary kanji common in J-Pop/J-Rock/Anime lyrics that IPADIC marks as UNK.
/// Expanded to kana before morphological analysis so verb stems conjugate naturally
/// (e.g. `踠いているんだろう？` -> `もがいているんだろう？` -> `mogaite iru ndarou?`).
const JA_RARE_KANJI: &[(&str, &str)] = &[
    ("音圧", "おんあつ "),
    ("見做", "みな"),
    ("看做", "みな"),
    ("藻掻", "もが"),
    ("踠", "もが"),
    ("彷徨", "さまよ"),
    ("躊躇", "ためら"),
    ("揺蕩", "たゆた"),
    ("佇", "たたず"),
    ("蹲", "うずくま"),
    ("跪", "ひざまず"),
    ("躓", "つまず"),
    ("囁", "ささや"),
    ("呟", "つぶや"),
    ("儚", "はかな"),
    ("眩", "まぶ"),
    ("煌", "きら"),
    ("滲", "にじ"),
    ("軋", "きし"),
    ("縋", "すが"),
    ("掠", "かす"),
    ("翳", "かざ"),
    ("紡", "つむ"),
    ("繋", "つな"),
    ("抗", "あらが"),
    ("疼", "うず"),
    ("咽", "むせ"),
    ("喘", "あえ"),
    ("悶", "もだ"),
    ("喚", "わめ"),
    ("唸", "うな"),
    ("呻", "うめ"),
    ("嗤", "わら"),
    ("嘲", "あざけ"),
    ("蔑", "さげす"),
    ("貶", "おとし"),
    ("咎", "とが"),
    ("赦", "ゆる"),
    ("贖", "あがな"),
    ("怯", "おび"),
    ("慄", "おのの"),
    ("蠢", "うごめ"),
    ("貪", "むさぼ"),
    ("蝕", "むしば"),
    ("抉", "えぐ"),
    ("穿", "うが"),
    ("纏", "まと"),
    ("翻", "ひるがえ"),
    ("靡", "なび"),
    ("綻", "ほころ"),
    ("辿", "たど"),
    ("燻", "くすぶ"),
    ("蕩", "とろ"),
    ("掴", "つか"),
    ("掬", "すく"),
    ("拭", "ぬぐ"),
    ("晒", "さら"),
    ("曝", "さら"),
    ("覗", "のぞ"),
    ("睨", "にら"),
    ("穢", "けが"),
    ("脆", "もろ"),
    ("歪", "ゆが"),
    ("朧", "おぼろ"),
    ("睫毛", "まつげ"),
    ("瞼", "まぶた"),
    ("掌", "てのひら"),
    ("踵", "かかと"),
    ("棘", "とげ"),
    ("枷", "かせ"),
    ("雫", "しずく"),
    ("飛沫", "しぶき"),
    ("陽炎", "かげろう"),
    ("蜃気楼", "しんきろう"),
    ("黄昏", "たそがれ"),
    ("嗚呼", "ああ"),
    ("此処", "ここ"),
    ("其処", "そこ"),
    ("彼処", "あそこ"),
    ("何処", "どこ"),
    ("貴方", "あなた"),
    ("貴女", "あなた"),
    ("何故", "なぜ"),
];

fn normalize_rare_ja_kanji(text: &str) -> String {
    if !text.chars().any(|c| matches!(c as u32, 0x4E00..=0x9FFF)) {
        return text.to_string();
    }
    let mut out = text.to_string();
    for &(kanji, kana) in JA_RARE_KANJI {
        if out.contains(kanji) {
            out = out.replace(kanji, kana);
        }
    }
    out
}

/// Fallback Katakana readings for individual kanji whose IPADIC reading is `"*"` (UNK/suffix).
fn ja_unk_kanji_kana(ch: char) -> Option<&'static str> {
    match ch {
        '圧' => Some("アツ"),
        '做' | '為' => Some("ナ"),
        '迄' => Some("マデ"),
        '儘' | '侭' => Some("ママ"),
        '只' | '唯' => Some("タダ"),
        '尚' | '猶' => Some("ナオ"),
        '筈' => Some("ハズ"),
        '甦' => Some("ヨミガエ"),
        '唄' => Some("ウタ"),
        '翔' => Some("カ"),
        '堕' | '墜' => Some("オ"),
        '焔' => Some("ホノオ"),
        '燼' => Some("ジン"),
        '屑' => Some("クズ"),
        '騙' => Some("ダマ"),
        '欺' => Some("アザム"),
        '齧' => Some("カジ"),
        '呑' => Some("ノ"),
        '吠' => Some("ホ"),
        '轟' => Some("トドロ"),
        '朽' => Some("ク"),
        '暴' => Some("アバ"),
        '癒' => Some("イヤ"),
        '痕' => Some("アト"),
        '骸' => Some("ムクロ"),
        '屍' => Some("シカバネ"),
        '檻' => Some("オリ"),
        '牙' => Some("キバ"),
        '鱗' => Some("ウロコ"),
        '罠' => Some("ワナ"),
        '睨' => Some("ニラ"),
        '覗' => Some("ノゾ"),
        _ => None,
    }
}

fn fallback_surface_kana(surface: &str) -> String {
    let mut out = String::with_capacity(surface.len() * 2);
    for ch in surface.chars() {
        if let Some(k) = ja_unk_kanji_kana(ch) {
            out.push_str(k);
        } else {
            let code = ch as u32;
            if (0x3041..=0x3096).contains(&code) {
                out.push(char::from_u32(code + 0x60).unwrap_or(ch));
            } else {
                out.push(ch);
            }
        }
    }
    out
}

pub fn romanize_japanese(text: &str) -> String {
    let normalized = normalize_rare_ja_kanji(text);
    let Some(segmenter) = ja_segmenter() else {
        return katakana_to_hepburn(&hiragana_to_katakana(&normalized));
    };
    let Ok(mut tokens) = segmenter.segment(Cow::Borrowed(&normalized)) else {
        return katakana_to_hepburn(&hiragana_to_katakana(&normalized));
    };

    // Group tokens into natural Japanese karaoke words (in Katakana) before Hepburn conversion
    // so sokuon (ッ) across stem + suffix (笑っ + て -> ワラッテ -> waratte) converts cleanly!
    let mut words: Vec<(String, String)> = Vec::new(); // (kana_word, last_pos)

    for tok in tokens.iter_mut() {
        let surface = tok.surface.to_string();
        let surface = surface.as_str();
        if surface.trim().is_empty() {
            continue;
        }
        let details: Vec<&str> = tok.details();
        let pos = details.first().copied().unwrap_or("");
        let sub_pos = details.get(1).copied().unwrap_or("");
        let reading = details.get(7).copied().unwrap_or("*");
        let pron = details.get(8).copied().unwrap_or("*");

        // Determine the best Katakana reading for this token:
        // - Particles は -> ワ (wa) and へ -> エ (e) use pronunciation.
        // - Standalone 君 (not a name suffix) uses キミ (kimi) for lyrics.
        // - Otherwise IPADIC reading (index 7), falling back to hiragana->katakana of surface.
        let tok_kana: String = if pos == "助詞" && surface == "は" {
            "ワ".to_string()
        } else if pos == "助詞" && surface == "へ" {
            "エ".to_string()
        } else if surface == "君" && sub_pos != "接尾" {
            "キミ".to_string()
        } else if reading != "*" && !reading.is_empty() {
            reading.to_string()
        } else if pron != "*" && !pron.is_empty() {
            pron.to_string()
        } else {
            fallback_surface_kana(surface)
        };

        let attach = words.last().is_some_and(|(prev_kana, prev_pos)| {
            should_attach_to_prev(prev_kana, surface, pos, sub_pos, prev_pos)
        });

        if attach {
            if let Some((prev_kana, prev_pos)) = words.last_mut() {
                prev_kana.push_str(&tok_kana);
                *prev_pos = pos.to_string();
            }
        } else {
            words.push((tok_kana, pos.to_string()));
        }
    }

    words
        .into_iter()
        .map(|(kana, _)| katakana_to_hepburn(&kana))
        .filter(|w| !w.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" 、", ",")
        .replace(" 。", ".")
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

    fn romanize_pieces(&self, pieces: &[(&str, bool)], lang: SongLanguage) -> Option<Vec<String>> {
        match lang {
            SongLanguage::Ko => romanize_korean_pieces(pieces),
            SongLanguage::Zh => romanize_chinese_pieces(pieces),
            SongLanguage::Ja | SongLanguage::Other => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn romanizes_korean_with_phonological_rules() {
        assert_eq!(romanize_korean("안녕하세요 사랑해"), "annyeonghaseyo saranghae");
        // Liaison
        assert_eq!(romanize_korean("있어"), "isseo");
        assert_eq!(romanize_korean("한국어"), "hangugeo");
        assert_eq!(romanize_korean("알아"), "ara");
        assert_eq!(romanize_korean("빛이"), "bichi");
        assert_eq!(romanize_korean("좋아"), "joa");
        assert_eq!(romanize_korean("많아"), "mana");
        // Palatalization
        assert_eq!(romanize_korean("같이"), "gachi");
        // Nasalization
        assert_eq!(romanize_korean("합니다"), "hamnida");
        assert_eq!(romanize_korean("없는"), "eomneun");
        assert_eq!(romanize_korean("있는"), "inneun");
        // Liquidization & double-l
        assert_eq!(romanize_korean("몰라"), "molla");
        assert_eq!(romanize_korean("달려"), "dallyeo");
        assert_eq!(romanize_korean("원래"), "wollae");
        // Aspiration
        assert_eq!(romanize_korean("좋다"), "jota");
        assert_eq!(romanize_korean("어떻게"), "eotteoke");
        assert_eq!(romanize_korean("못해"), "motae");
        // Double finals
        assert_eq!(romanize_korean("없어"), "eopseo");
        assert_eq!(romanize_korean("삶"), "sam");
    }

    #[test]
    fn romanizes_korean_pieces_preserving_cross_syllable_context() {
        let pieces = vec![("있", false), ("어", false), ("몰", true), ("라", false)];
        let out = romanize_korean_pieces(&pieces).unwrap();
        assert_eq!(out, vec!["i", "sseo", "mol", "la"]);
    }

    #[test]
    fn romanizes_chinese_with_polyphone_disambiguation() {
        assert_eq!(romanize_chinese("你好世界"), "ni hao shi jie");
        assert_eq!(romanize_chinese("音乐很快乐"), "yin yue hen kuai le");
        assert_eq!(romanize_chinese("为什么没有感觉"), "wei shen me mei you gan jue");
        assert_eq!(romanize_chinese("重新长大"), "chong xin zhang da");
        assert_eq!(romanize_chinese("忘不了"), "wang bu liao");
    }

    #[test]
    fn romanizes_chinese_pieces_with_polyphones() {
        let pieces = vec![("音", false), ("乐", false), ("快", true), ("乐", false)];
        let out = romanize_chinese_pieces(&pieces).unwrap();
        assert_eq!(out, vec!["yin", "yue", "kuai", "le"]);
    }

    #[test]
    fn romanizes_japanese_with_lyric_kanji_and_particles() {
        assert_eq!(romanize_japanese("君の名は"), "kimi no na wa");
        assert_eq!(romanize_japanese("君は僕の光"), "kimi wa boku no hikari");
        assert_eq!(romanize_japanese("明日へ走れ"), "ashita e hashire");
        assert_eq!(romanize_japanese("空を見上げて"), "sora o miagete");
        assert_eq!(
            romanize_japanese("笑ってしまうほど無残に砕けて散った"),
            "waratte shimau hodo muzan ni kudakete chitta"
        );
        assert_eq!(
            romanize_japanese("白か黒かもわからない世界だ"),
            "shiro ka kuro ka mo wakaranai sekai da"
        );
        // Rare literary kanji not in IPADIC (e.g. 踠く, 儚い, 彷徨う)
        assert_eq!(
            romanize_japanese("踠いているんだろう？"),
            "mogaite iru ndarou？"
        );
        assert_eq!(romanize_japanese("儚い夢"), "hakanai yume");
        assert_eq!(
            romanize_japanese("見做さないでいただきたい"),
            "minasanaide itadakitai"
        );
        assert_eq!(
            romanize_japanese("音圧うならせ論破"),
            "on atsu unarase ronpa"
        );
        // Multi-kanji compound containing 君 should NOT be broken into kimi
        let compound = romanize_japanese("君臨");
        assert!(compound.contains("kun"), "expected kunrin, got {compound}");
    }
}
