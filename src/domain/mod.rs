pub mod lrc;
pub mod matching;
pub mod ttml;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

pub const OFFSET_MIN_MS: i64 = -3000;
pub const OFFSET_MAX_MS: i64 = 3000;
pub const OFFSET_STEP_MS: i64 = 50;

pub const SONG_OFFSET_MIN_MS: i64 = -5000;
pub const SONG_OFFSET_MAX_MS: i64 = 5000;

pub const SCALE_MIN_PCT: u32 = 50;
pub const SCALE_MAX_PCT: u32 = 250;
pub const SCALE_STEP_PCT: u32 = 1;

pub const OPACITY_MIN_PCT: u32 = 0;
pub const OPACITY_MAX_PCT: u32 = 100;
pub const OPACITY_STEP_PCT: u32 = 1;

pub const FONT_MIN_PX: u32 = 8;
pub const FONT_MAX_PX: u32 = 48;

pub const ACCENT_PRESETS: [([u8; 3], &str); 6] = [
    ([30, 215, 96], "Spotify"),
    ([134, 118, 255], "Iris"),
    ([56, 189, 248], "Sky"),
    ([251, 191, 36], "Gold"),
    ([251, 113, 133], "Coral"),
    ([244, 244, 245], "White"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongLanguage {
    Ja,
    Ko,
    Zh,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RomajiMode {
    #[default]
    Both,
    Romaji,
    Original,
}

impl RomajiMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Both => Self::Romaji,
            Self::Romaji => Self::Original,
            Self::Original => Self::Both,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Both",
            Self::Romaji => "Romaji",
            Self::Original => "Orig",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StartupMode {
    #[default]
    Off,
    AtLogin,
    WhenMediaPlays,
}

impl StartupMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::AtLogin => "On Windows",
            Self::WhenMediaPlays => "When media plays",
        }
    }

    pub fn runs_at_login(self) -> bool {
        !matches!(self, Self::Off)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExpandTrigger {
    Hover,
    #[default]
    Click,
}

impl ExpandTrigger {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hover => "Hover",
            Self::Click => "Click",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HorizontalAlign {
    Left,
    #[default]
    Center,
    Right,
    BottomLeft,
    BottomCenter,
    BottomRight,
    Floating,
}

impl HorizontalAlign {
    pub fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomCenter | Self::BottomRight)
    }

    pub fn is_floating(self) -> bool {
        matches!(self, Self::Floating)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Top Left",
            Self::Center => "Top Center",
            Self::Right => "Top Right",
            Self::BottomLeft => "Bottom Left",
            Self::BottomCenter => "Bottom Center",
            Self::BottomRight => "Bottom Right",
            Self::Floating => "Floating",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MediaSource {
    #[default]
    SpotifyOnly,
    AnyPlayer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AccentMode {
    #[default]
    AlbumArt,
    Fixed([u8; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BgEffect {
    #[default]
    Animated,
    Ambient,
    Solid,
}

impl BgEffect {
    pub fn cycle(self) -> Self {
        match self {
            Self::Animated => Self::Ambient,
            Self::Ambient => Self::Solid,
            Self::Solid => Self::Animated,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Animated => "Animated",
            Self::Ambient => "Ambient",
            Self::Solid => "Solid",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KaraokeEffect {
    #[default]
    Glow,
    Bounce,
    Sweep,
    Highlight,
    LineFocus,
    Fade,
}

impl KaraokeEffect {
    pub fn cycle(self) -> Self {
        match self {
            Self::Glow => Self::Bounce,
            Self::Bounce => Self::Sweep,
            Self::Sweep => Self::Highlight,
            Self::Highlight => Self::LineFocus,
            Self::LineFocus => Self::Fade,
            Self::Fade => Self::Glow,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Glow => "Glow",
            Self::Bounce => "Bounce",
            Self::Sweep => "Sweep",
            Self::Highlight => "Highlight",
            Self::LineFocus => "Line Focus",
            Self::Fade => "Line Fade",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlayerLayout {
    #[default]
    SideBySide,
    Classic,
    LyricsBar,
}

impl PlayerLayout {
    pub fn cycle(self) -> Self {
        match self {
            Self::SideBySide => Self::Classic,
            Self::Classic => Self::LyricsBar,
            Self::LyricsBar => Self::SideBySide,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SideBySide => "Side by side",
            Self::Classic => "Classic",
            Self::LyricsBar => "Lyrics bar",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PillStyle {
    #[default]
    Lyrics,
    Karaoke,
    MinimalArt,
}

impl PillStyle {
    pub fn cycle(self) -> Self {
        match self {
            Self::Lyrics => Self::Karaoke,
            Self::Karaoke => Self::MinimalArt,
            Self::MinimalArt => Self::Lyrics,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lyrics => "Lyrics",
            Self::Karaoke => "Karaoke",
            Self::MinimalArt => "Minimal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    Toggle,
    Next,
    Prev,
    Seek(i64),
}

#[derive(Debug, Clone)]
pub struct AlbumArt {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA8 bytes ready for Direct2D `ID2D1Bitmap`
    pub bgra_premul: Vec<u8>,
    /// Extracted vibrant accent RGB (0.0..=1.0)
    pub accent_rgb: Option<(f32, f32, f32)>,
    /// 4 quadrant palette colors (TL, TR, BL, BR) in RGB (0.0..=1.0) for fallback mesh
    pub palette: [(f32, f32, f32); 4],
    /// Pre-blurred saturated 48x48 premultiplied BGRA8 texture for Spicy Lyrics / Apple Music rotating background
    pub bg_blur_w: u32,
    pub bg_blur_h: u32,
    pub bg_blur_bgra: Vec<u8>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MediaState {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub source_app: String,
    pub album_art: Option<Arc<AlbumArt>>,
}

impl MediaState {
    pub fn track_key(&self) -> String {
        format!("{}::{}", self.artist, self.title)
    }
}

/// Where a record came from, in order of preference when sources are otherwise equal.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum LyricsSource {
    /// Pushed by Spotify through the bridge (wins tie-breakers when scores are equal).
    Spotify,
    Amll,
    Kugou,
    Netease,
    QqMusic,
    #[default]
    Lrclib,
    Musixmatch,
}

impl LyricsSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Amll => "AMLL",
            Self::Kugou => "Kugou",
            Self::Netease => "NetEase",
            Self::QqMusic => "QQ Music",
            Self::Lrclib => "LRCLIB",
            Self::Musixmatch => "Musixmatch",
            Self::Spotify => "Spotify",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsRecord {
    /// The title the lyrics were made for, when the source says.
    #[serde(default)]
    pub track_name: Option<String>,
    /// Who the source credits the song to, when it says.
    #[serde(default)]
    pub artist_name: Option<String>,
    pub duration: Option<f64>,
    #[serde(default)]
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
    #[serde(default)]
    pub ttml_lyrics: Option<String>,
    /// Word-timed NetEase YRC, Kugou KRC, or Spicy Lyrics bridge text.
    #[serde(default)]
    pub word_lyrics: Option<String>,
    /// Provider romanization for `word_lyrics`: per timed line, per syllable.
    #[serde(skip)]
    pub word_romaji: Vec<Vec<String>>,
    #[serde(skip)]
    pub source: LyricsSource,
}

impl LyricsRecord {
    pub fn has_synced_content(&self) -> bool {
        self.instrumental
            || self
                .ttml_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || self
                .word_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || self
                .synced_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn has_usable_content(&self) -> bool {
        self.has_synced_content()
            || self
                .plain_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct LyricWord {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Start offset in UTF-16 code units inside the parent line string (for DirectWrite)
    pub utf16_start: u32,
    /// Length in UTF-16 code units inside the parent line string
    pub utf16_len: u32,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub words: Vec<LyricWord>,
    pub romanized_text: Option<String>,
    pub romanized_words: Vec<LyricWord>,
    /// Backing vocals sung over this line, shown on their own row.
    pub background: Option<Box<LyricLine>>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct TrackLyrics {
    /// `None` when nothing was found.
    pub source: Option<LyricsSource>,
    pub lines: Vec<LyricLine>,
    /// The source timed each word itself; otherwise word timing is only estimated.
    pub word_timed: bool,
    pub plain_lyrics: Option<String>,
    pub instrumental: bool,
    pub language: Option<SongLanguage>,
}

fn ok_or_default<'de, T, D>(deserializer: D) -> Result<T, D::Error>
where
    T: Deserialize<'de> + Default,
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(T::deserialize(val).unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub start_with_windows: bool,
    #[serde(deserialize_with = "ok_or_default")]
    pub startup_mode: StartupMode,
    #[serde(deserialize_with = "ok_or_default")]
    pub expand_trigger: ExpandTrigger,
    pub hide_when_idle: bool,
    pub click_through: bool,
    pub pinned_expanded: bool,
    pub monitor_index: usize,
    #[serde(deserialize_with = "ok_or_default")]
    pub island_position: HorizontalAlign,
    /// Saved center `(x, y)` in screen pixels when `island_position` is `Floating`.
    #[serde(default)]
    pub floating_pos: Option<(i32, i32)>,
    pub island_scale_pct: u32,
    pub opacity_pct: u32,
    #[serde(deserialize_with = "ok_or_default")]
    pub accent_mode: AccentMode,
    #[serde(deserialize_with = "ok_or_default")]
    pub bg_effect: BgEffect,
    #[serde(deserialize_with = "ok_or_default")]
    pub player_layout: PlayerLayout,
    #[serde(deserialize_with = "ok_or_default")]
    pub pill_style: PillStyle,
    #[serde(deserialize_with = "ok_or_default")]
    pub romaji_mode: RomajiMode,
    #[serde(deserialize_with = "ok_or_default")]
    pub karaoke_effect: KaraokeEffect,
    pub lyrics_font_px: u32,
    pub offset_ms: i64,
    pub song_offsets: HashMap<String, i64>,
    /// Source the user picked per song because the automatic one was wrong.
    #[serde(deserialize_with = "ok_or_default")]
    pub lyrics_choices: HashMap<String, LyricsSource>,
    #[serde(deserialize_with = "ok_or_default")]
    pub media_source: MediaSource,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            startup_mode: StartupMode::Off,
            expand_trigger: ExpandTrigger::Click,
            hide_when_idle: false,
            click_through: false,
            pinned_expanded: false,
            monitor_index: 0,
            island_position: HorizontalAlign::Center,
            floating_pos: None,
            island_scale_pct: 100,
            opacity_pct: 100,
            accent_mode: AccentMode::AlbumArt,
            bg_effect: BgEffect::Animated,
            player_layout: PlayerLayout::SideBySide,
            pill_style: PillStyle::Lyrics,
            romaji_mode: RomajiMode::Both,
            karaoke_effect: KaraokeEffect::Glow,
            lyrics_font_px: 18,
            offset_ms: 0,
            song_offsets: HashMap::new(),
            lyrics_choices: HashMap::new(),
            media_source: MediaSource::SpotifyOnly,
        }
    }
}

impl AppSettings {
    pub fn clamped(mut self) -> Self {
        if self.startup_mode == StartupMode::Off && self.start_with_windows {
            self.startup_mode = StartupMode::AtLogin;
        }
        self.start_with_windows = self.startup_mode.runs_at_login();
        self.island_scale_pct = self.island_scale_pct.clamp(SCALE_MIN_PCT, SCALE_MAX_PCT);
        self.opacity_pct = self.opacity_pct.clamp(OPACITY_MIN_PCT, OPACITY_MAX_PCT);
        self.lyrics_font_px = self.lyrics_font_px.clamp(FONT_MIN_PX, FONT_MAX_PX);
        self.offset_ms = self.offset_ms.clamp(OFFSET_MIN_MS, OFFSET_MAX_MS);
        for val in self.song_offsets.values_mut() {
            *val = (*val).clamp(SONG_OFFSET_MIN_MS, SONG_OFFSET_MAX_MS);
        }
        self
    }

    pub fn set_startup_mode(&mut self, mode: StartupMode) {
        self.startup_mode = mode;
        self.start_with_windows = mode.runs_at_login();
    }

    pub fn should_hide_when_idle(&self) -> bool {
        self.hide_when_idle
    }

    #[cfg(test)]
    pub fn from_json_str(raw: &str) -> Self {
        Self::try_from_json_str(raw).unwrap_or_default()
    }

    /// `None` when the text is not valid settings JSON.
    pub fn try_from_json_str(raw: &str) -> Option<Self> {
        // Notepad and PowerShell may save a BOM, which would otherwise reset every setting.
        serde_json::from_str::<Self>(raw.trim_start_matches('\u{feff}'))
            .ok()
            .map(Self::clamped)
    }

    pub fn adjust_offset(&mut self, delta_ms: i64) {
        self.offset_ms = self
            .offset_ms
            .saturating_add(delta_ms)
            .clamp(OFFSET_MIN_MS, OFFSET_MAX_MS);
    }

    pub fn adjust_song_offset(&mut self, track_key: &str, delta_ms: i64) {
        if track_key.is_empty() {
            return;
        }
        let next = self
            .song_offsets
            .get(track_key)
            .copied()
            .unwrap_or(0)
            .saturating_add(delta_ms)
            .clamp(SONG_OFFSET_MIN_MS, SONG_OFFSET_MAX_MS);
        if next == 0 {
            self.song_offsets.remove(track_key);
        } else {
            self.song_offsets.insert(track_key.to_string(), next);
        }
    }

    /// Remembers the source after `shown` for this song. Does nothing without an alternative.
    pub fn choose_next_lyrics_source(
        &mut self,
        track_key: &str,
        shown: Option<LyricsSource>,
        available: &[LyricsSource],
    ) {
        let at = available.iter().position(|s| Some(*s) == shown);
        let next = at.map_or(0, |i| (i + 1) % available.len().max(1));
        if let Some(&source) = available.get(next) {
            if !track_key.is_empty() && Some(source) != shown {
                self.lyrics_choices.insert(track_key.to_string(), source);
            }
        }
    }

    pub fn effective_offset_ms(&self, track_key: &str) -> i64 {
        let per_song = if track_key.is_empty() {
            0
        } else {
            self.song_offsets.get(track_key).copied().unwrap_or(0)
        };
        self.offset_ms.saturating_add(per_song)
    }
}

/// After the reported position stays the same this long during playback, the player is
/// treated as not reporting progress.
const STALL_MS: i64 = 1500;

/// Keeps lyrics moving for players that report a frozen position (or none) while playing.
#[derive(Debug, Default)]
pub struct StallClock {
    /// Track, last reported position, and when that position was first seen.
    last: Option<(String, i64, i64)>,
}

impl StallClock {
    /// The position to show, given the player's `reported_ms` at wall-clock `now_ms`.
    pub fn position(&mut self, track: &str, reported_ms: i64, duration_ms: i64, playing: bool, now_ms: i64) -> i64 {
        let fresh = !matches!(&self.last, Some((t, p, _)) if t == track && *p == reported_ms);
        if fresh || !playing {
            self.last = Some((track.to_string(), reported_ms, now_ms));
            return reported_ms;
        }
        let since = self.last.as_ref().map_or(0, |l| now_ms - l.2);
        if since < STALL_MS {
            return reported_ms;
        }
        let pos = reported_ms + since;
        if duration_ms > 0 { pos.min(duration_ms) } else { pos }
    }
}

pub fn interpolate_position_ms(
    base_pos_ms: i64,
    duration_ms: i64,
    is_playing: bool,
    updated_ft_100ns: Option<i64>,
    now_ft_100ns: Option<i64>,
) -> i64 {
    let base = base_pos_ms.max(0);
    let dur = duration_ms.max(0);

    let mut pos = base;
    if is_playing {
        if let (Some(updated), Some(now)) = (updated_ft_100ns, now_ft_100ns) {
            if updated > 0 && now > updated {
                let delta_ms = (now - updated) / 10_000;
                if delta_ms < 3_600_000 {
                    pos = base.saturating_add(delta_ms);
                }
            }
        }
    }

    if dur > 0 {
        pos.clamp(0, dur)
    } else {
        pos.max(0)
    }
}

pub trait MediaSessionPort: Send + Sync + 'static {
    fn read_current_media(&self, source: MediaSource) -> Result<Option<MediaState>, String>;
    fn send_control(&self, action: MediaAction, source: MediaSource) -> Result<(), String>;
}

pub trait LyricsProviderPort: Send + Sync + 'static {
    fn warmup(&self) {}

    /// Every candidate this provider has for the track; the caller picks the best one.
    fn fetch(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<Vec<LyricsRecord>, String>;

    /// Like `fetch`, plus whether every source answered. A partial result is shown but
    /// fetched again the next time the song starts.
    fn fetch_all(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_sec: Option<f64>,
    ) -> Result<(Vec<LyricsRecord>, bool), String> {
        self.fetch(track_name, artist_name, album_name, duration_sec)
            .map(|records| (records, true))
    }
}

/// Lyrics pushed by Spotify itself for the track it is playing.
#[derive(Debug, Deserialize)]
pub struct BridgeTrack {
    pub title: String,
    pub artist: String,
    #[serde(flatten)]
    pub record: LyricsRecord,
}

/// A position older than this means Spotify stopped reporting, so Windows is trusted again.
const BRIDGE_CLOCK_MAX_AGE_MS: i64 = 3000;

/// Playback position as Spotify itself reports it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeClock {
    pub title: String,
    pub artist: String,
    pub position_ms: i64,
    pub is_playing: bool,
    #[serde(default)]
    pub art_url: Option<String>,
}

impl BridgeClock {
    /// Position `age_ms` after it was received; `None` once it is too old to trust.
    pub fn position_after(&self, age_ms: i64) -> Option<i64> {
        if !(0..=BRIDGE_CLOCK_MAX_AGE_MS).contains(&age_ms) {
            return None;
        }
        let elapsed = if self.is_playing { age_ms } else { 0 };
        Some(self.position_ms.max(0).saturating_add(elapsed))
    }
}

pub trait LyricsBridgePort: Send + Sync + 'static {
    /// The most recently received track, if any.
    fn latest(&self) -> Option<Arc<BridgeTrack>>;

    /// The most recently received position and how many milliseconds ago it arrived.
    fn clock(&self) -> Option<(BridgeClock, i64)>;

    /// Optional callback invoked immediately when new position or lyrics arrive from Spotify.
    fn set_wake_callback(&self, _cb: Box<dyn Fn() + Send + Sync>) {}
}

pub trait RomanizerPort: Send + Sync + 'static {
    fn romanize(&self, text: &str, lang: SongLanguage) -> Option<String>;

    /// Romanizes a sequence of `(text, spaced_before)` pieces while preserving
    /// cross-syllable context (Korean phonological assimilation, Chinese polyphones).
    /// Returns `None` if no piece changed.
    fn romanize_pieces(&self, pieces: &[(&str, bool)], lang: SongLanguage) -> Option<Vec<String>> {
        let mut any_changed = false;
        let out = pieces
            .iter()
            .map(|(p, _)| match self.romanize(p, lang) {
                Some(r) => {
                    any_changed = true;
                    r
                }
                None => p.trim().to_string(),
            })
            .collect();
        any_changed.then_some(out)
    }
}

pub trait SettingsPort: Send + Sync + 'static {
    fn load(&self) -> AppSettings;
    fn save(&self, settings: &AppSettings);
}

pub trait StartupPort: Send + Sync + 'static {
    fn set_startup_mode(&self, mode: StartupMode) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stall_clock_advances_a_frozen_position() {
        let mut c = StallClock::default();
        assert_eq!(c.position("t", 5000, 0, true, 0), 5000);
        assert_eq!(c.position("t", 5000, 0, true, 1000), 5000);
        assert_eq!(c.position("t", 5000, 0, true, 4000), 9000);
        // A real update (seek) resyncs; pausing holds; a new track restarts.
        assert_eq!(c.position("t", 20000, 0, true, 4500), 20000);
        assert_eq!(c.position("t", 20000, 0, false, 9000), 20000);
        assert_eq!(c.position("u", 0, 3000, true, 9000), 0);
        assert_eq!(c.position("u", 0, 3000, true, 20000), 3000);
    }

    #[test]
    fn interpolates_and_clamps_playback_position() {
        let updated = 1_000_000_000i64;
        let now = updated + 25_000_000; // +2500ms
        assert_eq!(
            interpolate_position_ms(10_000, 200_000, true, Some(updated), Some(now)),
            12_500
        );
        assert_eq!(
            interpolate_position_ms(199_000, 200_000, true, Some(updated), Some(now)),
            200_000
        );
        assert_eq!(
            interpolate_position_ms(10_000, 200_000, false, Some(updated), Some(now)),
            10_000
        );
    }

    #[test]
    fn old_settings_json_keeps_values_and_fills_defaults() {
        let partial = "\u{feff}{\"romaji_mode\":\"Romaji\",\"offset_ms\":400}";
        let loaded = AppSettings::from_json_str(partial);
        assert_eq!(loaded.romaji_mode, RomajiMode::Romaji);
        assert_eq!(loaded.offset_ms, 400);
        assert!(!loaded.pinned_expanded);
        assert_eq!(loaded.expand_trigger, ExpandTrigger::Click);
        assert_eq!(loaded.island_position, HorizontalAlign::Center);
        assert_eq!(loaded.island_position.label(), "Top Center");
        assert_eq!(HorizontalAlign::Left.label(), "Top Left");
        assert_eq!(HorizontalAlign::Right.label(), "Top Right");
        assert_eq!(loaded.island_scale_pct, 100);
        assert_eq!(loaded.opacity_pct, 100);
        assert_eq!(loaded.lyrics_font_px, 18);
        assert_eq!(loaded.media_source, MediaSource::SpotifyOnly);

        let with_unknown = r#"{"romaji_mode":"Original","offset_ms":-600,"unknown_old_key":123}"#;
        let loaded2 = AppSettings::from_json_str(with_unknown);
        assert_eq!(loaded2.romaji_mode, RomajiMode::Original);
        assert_eq!(loaded2.offset_ms, -600);
        assert!(!loaded2.pinned_expanded);
    }

    #[test]
    fn clamps_out_of_range_settings_on_load() {
        let high = AppSettings::from_json_str(
            r#"{"offset_ms":99999,"island_scale_pct":999,"opacity_pct":500,"lyrics_font_px":99,"song_offsets":{"A::B":99999}}"#,
        );
        assert_eq!(high.offset_ms, OFFSET_MAX_MS);
        assert_eq!(high.island_scale_pct, SCALE_MAX_PCT);
        assert_eq!(high.opacity_pct, OPACITY_MAX_PCT);
        assert_eq!(high.lyrics_font_px, FONT_MAX_PX);
        assert_eq!(high.song_offsets.get("A::B").copied(), Some(SONG_OFFSET_MAX_MS));

        let low = AppSettings::from_json_str(
            r#"{"offset_ms":-99999,"island_scale_pct":1,"opacity_pct":0,"lyrics_font_px":2,"song_offsets":{"A::B":-99999}}"#,
        );
        assert_eq!(low.offset_ms, OFFSET_MIN_MS);
        assert_eq!(low.island_scale_pct, SCALE_MIN_PCT);
        assert_eq!(low.opacity_pct, OPACITY_MIN_PCT);
        assert_eq!(low.lyrics_font_px, FONT_MIN_PX);
        assert_eq!(low.song_offsets.get("A::B").copied(), Some(SONG_OFFSET_MIN_MS));
    }

    #[test]
    fn cycles_and_saves_the_lyrics_source_per_song() {
        use LyricsSource::{Kugou, Netease, Spotify};
        let mut settings = AppSettings::default();
        let available = [Kugou, Netease, Spotify];
        settings.choose_next_lyrics_source("A::B", Some(Kugou), &available);
        assert_eq!(settings.lyrics_choices["A::B"], Netease);
        settings.choose_next_lyrics_source("A::B", Some(Spotify), &available);
        assert_eq!(settings.lyrics_choices["A::B"], Kugou);
        // No alternative: nothing is saved.
        settings.choose_next_lyrics_source("C::D", Some(Kugou), &[Kugou]);
        settings.choose_next_lyrics_source("C::D", None, &[]);
        assert!(!settings.lyrics_choices.contains_key("C::D"));

        let saved = serde_json::to_string(&settings).unwrap();
        assert_eq!(AppSettings::from_json_str(&saved), settings);
        // A source this version does not know must not wipe the other settings.
        let unknown = r#"{"opacity_pct":84,"lyrics_choices":{"A::B":"Future"}}"#;
        let loaded = AppSettings::from_json_str(unknown);
        assert_eq!(loaded.opacity_pct, 84);
        assert!(loaded.lyrics_choices.is_empty());
    }

    #[test]
    fn unknown_enum_variant_keeps_other_saved_settings() {
        let json = r#"{"player_layout":"SideBySidePanels","pill_style":"RingProgress","opacity_pct":84,"lyrics_font_px":19,"click_through":true}"#;
        let loaded = AppSettings::from_json_str(json);
        assert_eq!(loaded.player_layout, PlayerLayout::SideBySide);
        assert_eq!(loaded.pill_style, PillStyle::Lyrics);
        assert_eq!(loaded.opacity_pct, 84);
        assert_eq!(loaded.lyrics_font_px, 19);
        assert!(loaded.click_through);
    }

    #[test]
    fn startup_mode_migrates_legacy_flag_without_forcing_idle_hide() {
        let legacy = AppSettings::from_json_str(r#"{"start_with_windows":true}"#);
        assert_eq!(legacy.startup_mode, StartupMode::AtLogin);
        assert!(legacy.start_with_windows);
        assert!(!legacy.should_hide_when_idle());

        let mut s = AppSettings::default();
        s.set_startup_mode(StartupMode::WhenMediaPlays);
        assert!(s.start_with_windows);
        assert!(!s.hide_when_idle);
        assert!(!s.should_hide_when_idle());

        let saved = serde_json::to_string(&s).unwrap();
        let reloaded = AppSettings::from_json_str(&saved);
        assert_eq!(reloaded.startup_mode, StartupMode::WhenMediaPlays);
        assert!(!reloaded.should_hide_when_idle());

        s.set_startup_mode(StartupMode::Off);
        assert!(!s.start_with_windows);
        assert_eq!(s.startup_mode, StartupMode::Off);
    }
}
