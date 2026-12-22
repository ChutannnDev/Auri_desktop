use crate::domain::{RomanizerPort, SongLanguage};
use pinyin::ToPinyin;

// ---------------------------------------------------------------------------
// Korean (Revised Romanization with phonological assimilation rules)
// ---------------------------------------------------------------------------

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

        // 1. Liaison (연음) & palatalization (구개음화) before silent ㅇ (11)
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

        // 2. Aspiration (거센소리되기): ㅎ/ㄶ/ㅀ + ㄱ/ㄷ/ㅂ/ㅈ -> ㅋ/ㅌ/ㅍ/ㅊ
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

        // 3. Double-final coda reduction before consonants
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

        // 4. Nasalization (비음화)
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

        // 5. Liquidization (유음화) & ㄹ+ㄹ -> ll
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
            let start = i;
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
            let _ = start;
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

// ---------------------------------------------------------------------------
// Chinese (Pinyin with lyric polyphone / 多音字 disambiguation)
// ---------------------------------------------------------------------------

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
        for &(word, readings) in ZH_POLYPHONE_WORDS {
            let wchars: Vec<char> = word.chars().collect();
            if wchars.len() <= chars.len() - i && chars[i..i + wchars.len()] == wchars[..] {
                for (k, &r) in readings.iter().enumerate() {
                    mapped[i + k] = Some(r);
                }
                matched_len = wchars.len();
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

// ---------------------------------------------------------------------------
// Japanese (Lyric-aware kanji disambiguation + kakasi + particle post-pass)
// ---------------------------------------------------------------------------

fn is_kanji(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3005)
}

/// Multi-character Japanese lyric words that `kakasi` frequently misreads or splits badly.
/// Replaced with hiragana (with surrounding word boundary spaces) before `kakasi::convert`.
const JA_COMPOUND_OVERRIDES: &[(&str, &str)] = &[
    ("いつまでも", "いつまでも"),
    ("愛してる", "あいしてる"),
    ("流れ星", "ながれぼし"),
    ("大丈夫", "だいじょうぶ"),
    ("物語", "ものがたり"),
    ("悲しみ", "かなしみ"),
    ("始まり", "はじまり"),
    ("終わり", "おわり"),
    ("気持ち", "きもち"),
    ("大好き", "だいすき"),
    ("幸せ", "しあわせ"),
    ("出会い", "であい"),
    ("今すぐ", "いますぐ"),
    ("今でも", "いまでも"),
    ("明日", "あした"),
    ("今日", "きょう"),
    ("昨日", "きのう"),
    ("今夜", "こんや"),
    ("一人", "ひとり"),
    ("二人", "ふたり"),
    ("大人", "おとな"),
    ("笑顔", "えがお"),
    ("言葉", "ことば"),
    ("本当", "ほんとう"),
    ("世界", "せかい"),
    ("時間", "じかん"),
    ("未来", "みらい"),
    ("永遠", "えいえん"),
    ("運命", "うんめい"),
    ("奇跡", "きせき"),
    ("約束", "やくそく"),
    ("記憶", "きおく"),
    ("秘密", "ひみつ"),
    ("背中", "せなか"),
    ("毎日", "まいにち"),
    ("何度", "なんど"),
    ("全て", "すべて"),
    ("誰か", "だれか"),
    ("何か", "なにか"),
    ("何処", "どこ"),
    ("何故", "なぜ"),
    ("想い", "おもい"),
    ("思い", "おもい"),
    ("願い", "ねがい"),
    ("祈り", "いのり"),
    ("痛み", "いたみ"),
    ("別れ", "わかれ"),
    ("好き", "すき"),
    ("嫌い", "きらい"),
    ("大切", "たいせつ"),
    ("星空", "ほしぞら"),
    ("夜空", "よぞら"),
    ("青空", "あおぞら"),
    ("花火", "はなび"),
    ("彼女", "かのじょ"),
    ("季節", "きせつ"),
    ("景色", "けしき"),
    ("太陽", "たいよう"),
    ("手紙", "てがみ"),
    ("写真", "しゃしん"),
    ("時計", "とけい"),
    ("魔法", "まほう"),
    ("瞬間", "しゅんかん"),
    ("理由", "りゆう"),
    ("意味", "いみ"),
    ("場所", "ばしょ"),
    ("音楽", "おんがく"),
    ("青春", "せいしゅん"),
    ("君達", "きみたち"),
    ("君ら", "きみら"),
];

/// Single-character Japanese lyric kanji overrides applied ONLY when NOT adjacent
/// to another kanji (so multi-kanji compounds like 君臨, 太郎君, 星空 stay intact).
fn ja_standalone_kanji_reading(ch: char) -> Option<&'static str> {
    match ch {
        '君' => Some("きみ"),
        '私' => Some("わたし"),
        '僕' => Some("ぼく"),
        '俺' => Some("おれ"),
        '彼' => Some("かれ"),
        '今' => Some("いま"),
        '何' => Some("なに"),
        '誰' => Some("だれ"),
        '空' => Some("そら"),
        '風' => Some("かぜ"),
        '星' => Some("ほし"),
        '夢' => Some("ゆめ"),
        '心' => Some("こころ"),
        '涙' => Some("なみだ"),
        '声' => Some("こえ"),
        '光' => Some("ひかり"),
        '影' => Some("かげ"),
        '夜' => Some("よる"),
        '朝' => Some("あさ"),
        '雨' => Some("あめ"),
        '雪' => Some("ゆき"),
        '花' => Some("はな"),
        '海' => Some("うみ"),
        '月' => Some("つき"),
        '愛' => Some("あい"),
        '恋' => Some("こい"),
        '目' => Some("め"),
        '手' => Some("て"),
        '胸' => Some("むね"),
        '瞳' => Some("ひとみ"),
        '翼' => Some("つばさ"),
        '歌' => Some("うた"),
        '音' => Some("おと"),
        '色' => Some("いろ"),
        '道' => Some("みち"),
        '街' => Some("まち"),
        '扉' => Some("とびら"),
        '鍵' => Some("かぎ"),
        '傷' => Some("きず"),
        '嘘' => Some("うそ"),
        '春' => Some("はる"),
        '夏' => Some("なつ"),
        '秋' => Some("あき"),
        '冬' => Some("ふゆ"),
        '鳥' => Some("とり"),
        '雲' => Some("くも"),
        '虹' => Some("にじ"),
        '炎' => Some("ほのお"),
        '氷' => Some("こおり"),
        '指' => Some("ゆび"),
        '名' => Some("な"),
        '人' => Some("ひと"),
        '時' => Some("とき"),
        '中' => Some("なか"),
        '前' => Some("まえ"),
        '上' => Some("うえ"),
        '下' => Some("した"),
        '隣' => Some("となり"),
        '側' => Some("そば"),
        '奥' => Some("おく"),
        '先' => Some("さき"),
        '事' => Some("こと"),
        '物' => Some("もの"),
        _ => None,
    }
}

fn preprocess_japanese(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;

    while i < chars.len() {
        // 1. Check multi-character compound overrides first
        let mut matched = false;
        for &(word, kana) in JA_COMPOUND_OVERRIDES {
            let wchars: Vec<char> = word.chars().collect();
            if wchars.len() <= chars.len() - i && chars[i..i + wchars.len()] == wchars[..] {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(kana);
                out.push(' ');
                i += wchars.len();
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }

        // 2. Standalone kanji override (only when NOT adjacent to another kanji)
        let ch = chars[i];
        let prev_kanji = i > 0 && is_kanji(chars[i - 1]);
        let next_kanji = i + 1 < chars.len() && is_kanji(chars[i + 1]);
        if !prev_kanji && !next_kanji {
            if let Some(kana) = ja_standalone_kanji_reading(ch) {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(kana);
                out.push(' ');
                i += 1;
                continue;
            }
        }

        // 3. Separate standalone particles は / へ after kanji/katakana/word boundary
        //    so kakasi keeps them as distinct tokens for post-pass conversion (wa / e).
        if (ch == 'は' || ch == 'へ') && i > 0 {
            let prev = chars[i - 1];
            let prev_is_noun_end = is_kanji(prev)
                || matches!(prev as u32, 0x30A0..=0x30FF)
                || out.ends_with(' ');
            if prev_is_noun_end {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push(ch);
                out.push(' ');
                i += 1;
                continue;
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}

fn postprocess_japanese_romaji(raw: &str) -> String {
    // Fix katakana long vowel marks that kakasi renders as '-' or '^'
    let mut cleaned = String::with_capacity(raw.len());
    let mut prev_vowel: Option<char> = None;
    for ch in raw.chars() {
        if matches!(ch, '^' | 'ー') {
            if let Some(v) = prev_vowel {
                cleaned.push(v);
            }
            continue;
        }
        if matches!(ch, 'a' | 'i' | 'u' | 'e' | 'o' | 'A' | 'I' | 'U' | 'E' | 'O') {
            prev_vowel = Some(ch.to_ascii_lowercase());
        } else if !ch.is_ascii_alphabetic() {
            prev_vowel = None;
        }
        cleaned.push(ch);
    }

    // Standardize Hepburn geminate "cch" -> "tch"
    let cleaned = cleaned.replace("cch", "tch");

    let raw_tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let mut out_tokens: Vec<String> = Vec::with_capacity(raw_tokens.len());

    for (idx, &tok) in raw_tokens.iter().enumerate() {
        // Standalone particle "ha" -> "wa" (skip laughter like "ha ha")
        if tok == "ha" && idx > 0 {
            let prev_is_ha = raw_tokens.get(idx.wrapping_sub(1)).copied() == Some("ha");
            let next_is_ha = raw_tokens.get(idx + 1).copied() == Some("ha");
            if !prev_is_ha && !next_is_ha {
                out_tokens.push("wa".to_string());
                continue;
            }
        }
        // Standalone particle "he" -> "e" when following a word
        if tok == "he" && idx > 0 {
            out_tokens.push("e".to_string());
            continue;
        }
        out_tokens.push(tok.to_string());
    }

    out_tokens.join(" ")
}

pub fn romanize_japanese(text: &str) -> String {
    let pre = preprocess_japanese(text);
    let converted = kakasi::convert(&pre);
    postprocess_japanese_romaji(&converted.romaji)
}

// ---------------------------------------------------------------------------
// Adapter
// ---------------------------------------------------------------------------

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
        assert_eq!(romanize_japanese("空を見上げて"), "sora wo miage te");
        // Multi-kanji compound containing 君 should NOT be broken into kimi
        let compound = romanize_japanese("君臨");
        assert!(compound.contains("kun"), "expected kunrin, got {compound}");
    }
}
