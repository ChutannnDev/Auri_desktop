use crate::domain::matching::{
    match_track, same_version, search_query_parts, sung_language, MatchRank,
};
use crate::domain::{LyricsProviderPort, LyricsRecord, LyricsSource, SongLanguage};
use serde_json::Value;
use std::time::Duration;

const SEARCH_URL: &str = "https://lyrics.kugou.com/search";
const DOWNLOAD_URL: &str = "https://lyrics.kugou.com/download";
const KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];
const MAX_KRC_BYTES: usize = 1024 * 1024;

pub struct KugouLyricsAdapter {
    agent: ureq::Agent,
}

impl KugouLyricsAdapter {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(8))
            .user_agent("Auri/0.2")
            .build();
        Self { agent }
    }

    fn search_candidates(
        &self,
        keyword: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<Candidate>, String> {
        let mut req = self
            .agent
            .get(SEARCH_URL)
            .query("ver", "1")
            .query("man", "yes")
            .query("client", "pc")
            .query("keyword", keyword);
        if let Some(dur) = duration_sec.filter(|d| *d > 0.0) {
            req = req.query("duration", &((dur * 1000.0).round() as i64).to_string());
        }
        let val: Value = req
            .call()
            .map_err(|e| format!("Kugou search failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Kugou search JSON decode failed: {e}"))?;
        Ok(parse_candidates(&val))
    }

    fn download_krc(&self, id: &str, accesskey: &str) -> Result<Option<String>, String> {
        let val: Value = self
            .agent
            .get(DOWNLOAD_URL)
            .query("ver", "1")
            .query("client", "pc")
            .query("id", id)
            .query("accesskey", accesskey)
            .query("fmt", "krc")
            .query("charset", "utf8")
            .call()
            .map_err(|e| format!("Kugou download failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Kugou download JSON decode failed: {e}"))?;
        Ok(val.get("content").and_then(|v| v.as_str()).and_then(decode_krc))
    }
}

struct Candidate {
    id: String,
    accesskey: String,
    duration_sec: f64,
    title: String,
    artists: String,
}

fn parse_candidates(val: &Value) -> Vec<Candidate> {
    let Some(arr) = val.get("candidates").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|c| {
            let text = |key: &str| c.get(key).and_then(|v| v.as_str()).map(str::to_string);
            Some(Candidate {
                id: text("id")?,
                accesskey: text("accesskey")?,
                duration_sec: c.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0,
                title: text("song").unwrap_or_default(),
                artists: text("singer").unwrap_or_default(),
            })
        })
        .collect()
}

/// KRC is `krc1` + XOR-obfuscated zlib data, base64 encoded.
fn decode_krc(content: &str) -> Option<String> {
    let bytes = decode_base64(content)?;
    let packed: Vec<u8> = bytes
        .strip_prefix(b"krc1")?
        .iter()
        .zip(KRC_KEY.iter().cycle())
        .map(|(b, k)| b ^ k)
        .collect();
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&packed, MAX_KRC_BYTES).ok()?;
    let text = String::from_utf8(raw).ok()?;
    Some(text.trim_start_matches('\u{feff}').to_string())
}

fn krc_title(krc: &str) -> Option<&str> {
    krc.lines()
        .find_map(|l| l.trim().strip_prefix("[ti:")?.strip_suffix(']'))
        .filter(|t| !t.trim().is_empty())
}

/// The `[language:...]` header is base64 JSON; track type 0 is the romanization.
fn parse_krc_romaji(krc: &str) -> Vec<Vec<String>> {
    let parse = || -> Option<Vec<Vec<String>>> {
        let encoded = krc
            .lines()
            .find_map(|l| l.trim().strip_prefix("[language:")?.strip_suffix(']'))?;
        let val: Value = serde_json::from_slice(&decode_base64(encoded)?).ok()?;
        let track = val
            .get("content")?
            .as_array()?
            .iter()
            .find(|t| t.get("type").and_then(|v| v.as_i64()) == Some(0))?;
        serde_json::from_value(track.get("lyricContent")?.clone()).ok()
    };
    parse().unwrap_or_default()
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => {
                    first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Kugou's `"Artist - Title"` search is case-sensitive (`"Iconic Heart"` misses `"ICONIC HEART"`,
/// `"LOOKS CAN KILL"` misses `"Looks Can Kill"`), so fall back through standard casings on a miss.
fn search_keywords(artist: &str, title: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(4);
    let mut push = |a: &str, t: &str| {
        let q = format!("{a} - {t}");
        if !out.contains(&q) {
            out.push(q);
        }
    };
    push(artist, title);
    let up_title = title.to_uppercase();
    let tc_title = title_case(title);
    let up_artist = artist.to_uppercase();
    push(artist, &up_title);
    push(artist, &tc_title);
    push(&up_artist, &up_title);
    push(&up_artist, &tc_title);
    out
}

fn select_kugou_records(
    track_name: &str,
    ranked: Vec<(MatchRank, Candidate)>,
    mut download: impl FnMut(&Candidate) -> Result<Option<String>, String>,
) -> Result<Vec<LyricsRecord>, String> {
    let mut records = Vec::new();
    let mut seen_langs = Vec::new();

    for (_, c) in ranked.into_iter().take(6) {
        let Some(krc) = download(&c)? else {
            continue;
        };
        // The search can list another release's file under the plain title.
        let name = krc_title(&krc).unwrap_or(&c.title).to_string();
        if !same_version(track_name, &name) {
            continue;
        }
        let rec = LyricsRecord {
            track_name: Some(name),
            artist_name: Some(c.artists.clone()),
            duration: (c.duration_sec > 0.0).then_some(c.duration_sec),
            word_romaji: parse_krc_romaji(&krc),
            word_lyrics: Some(krc),
            source: LyricsSource::Kugou,
            ..Default::default()
        };
        let lang = sung_language(&rec);
        if records.is_empty() {
            let check_more_langs = matches!(lang, Some(SongLanguage::Ko | SongLanguage::Ja));
            seen_langs.push(lang);
            records.push(rec);
            if !check_more_langs {
                break;
            }
        } else if !seen_langs.contains(&lang) {
            seen_langs.push(lang);
            records.push(rec);
        }
    }
    Ok(records)
}

impl LyricsProviderPort for KugouLyricsAdapter {
    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        _album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String> {
        // Kugou's lyric search finds many songs only when asked as "Artist - Title".
        let (title, artist) = search_query_parts(track_name, artist_name);
        let mut ranked: Vec<(MatchRank, Candidate)> = Vec::new();
        for keyword in search_keywords(artist, title) {
            let candidates = self.search_candidates(&keyword, duration_sec)?;
            ranked = candidates
                .into_iter()
                .filter_map(|c| {
                    let rank = match_track(
                        (track_name, artist_name, duration_sec),
                        (&c.title, &c.artists, c.duration_sec),
                    )?;
                    Some((rank, c))
                })
                .collect();
            if !ranked.is_empty() {
                break;
            }
        }
        ranked.sort_by_key(|(rank, _)| *rank);

        select_kugou_records(track_name, ranked, |c| self.download_krc(&c.id, &c.accesskey))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_base64(data: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
            for i in 0..=chunk.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            }
        }
        out
    }

    #[test]
    fn decodes_krc_and_its_romanization() {
        let header = encode_base64(br#"{"content":[{"type":0,"lyricContent":[["da re "]]}]}"#);
        let plain = format!("[language:{header}]\n[0,100]<0,100,0>x");
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(plain.as_bytes(), 6);
        let mut bytes = b"krc1".to_vec();
        bytes.extend(packed.iter().zip(KRC_KEY.iter().cycle()).map(|(b, k)| b ^ k));

        let krc = decode_krc(&encode_base64(&bytes)).unwrap();
        assert_eq!(krc, plain);
        assert_eq!(parse_krc_romaji(&krc), vec![vec!["da re ".to_string()]]);
    }

    #[test]
    fn generates_case_fallback_search_keywords() {
        let kw = search_keywords("Hearts2Hearts", "Iconic Heart");
        assert_eq!(kw[0], "Hearts2Hearts - Iconic Heart");
        assert!(kw.contains(&"Hearts2Hearts - ICONIC HEART".to_string()));

        let kw2 = search_keywords("Ive", "LOOKS CAN KILL");
        assert_eq!(kw2[0], "Ive - LOOKS CAN KILL");
        assert!(kw2.contains(&"IVE - Looks Can Kill".to_string()));
    }

    #[test]
    fn returns_first_krc_per_language_when_first_is_korean_or_japanese() {
        let cand = |id: &str| {
            (
                (0u8, 0i64),
                Candidate {
                    id: id.into(),
                    accesskey: "k".into(),
                    duration_sec: 189.0,
                    title: "ICONIC HEART".into(),
                    artists: "Hearts2Hearts".into(),
                },
            )
        };
        let krc_for = |ch: &str| {
            let line: String = (0..25).map(|i| format!("<{},50,0>{ch}", i * 50)).collect();
            format!("[ti:ICONIC HEART]\n[1000,2000]{line}")
        };
        let ranked = vec![cand("ko1"), cand("ko2"), cand("ja1"), cand("ja2")];
        let mut calls = 0;
        let out = select_kugou_records("ICONIC HEART", ranked, |c| {
            calls += 1;
            let body = if c.id.starts_with("ko") {
                krc_for("밤")
            } else {
                krc_for("あ")
            };
            Ok(Some(body))
        })
        .unwrap();
        assert_eq!(calls, 4);
        assert_eq!(out.len(), 2);
        assert_eq!(sung_language(&out[0]), Some(SongLanguage::Ko));
        assert_eq!(sung_language(&out[1]), Some(SongLanguage::Ja));

        // English first result stops immediately without downloading candidates 2..6.
        let mut en_calls = 0;
        let en_out = select_kugou_records("Song", vec![cand("en1"), cand("en2")], |_| {
            en_calls += 1;
            Ok(Some(krc_for("la")))
        })
        .unwrap();
        assert_eq!(en_calls, 1);
        assert_eq!(en_out.len(), 1);
    }
}
