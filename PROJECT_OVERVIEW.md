# Auri — Project Overview

> Ultra-lightweight native Windows Dynamic Island for **Spotify synced lyrics** (with offline JP/KR/ZH romanization) and upcoming **realtime video subtitles/captions**, inspired by **Komo Island's** layout and built in **Pure Rust (Win32 + Direct2D + DirectWrite)** so it runs effortlessly even on a 2010 PC.

---

## 1 · Feature Status

| Feature | Status | Scope / Notes | Module |
| --- | --- | --- | --- |
| **Music Player (Spotify / SMTC)** | Built (v0.2) | Zero-login Windows SMTC detection, album art, adaptive accent color, Prev / Play-Pause / Next controls | `src/infrastructure/smtc_adapter.rs` |
| **Realtime Synced Lyrics (Karaoke)** | Built (v0.2) | Spotify's own lyrics through the Spotify bridge when active; otherwise AMLL TTML, Kugou KRC, NetEase YRC/LRC and LRCLIB queried together; picked by title and language version (JP/KR/CN), then timing, then karaoke-sized word splitting; word-by-word glow (estimated for line-synced sources); interlude dots; backing vocals (bracketed or TTML `x-bg`) on their own row under the main line; timing offset (`-3.0s` to `+3.0s`) | `src/domain/matching.rs`, `src/domain/lrc.rs`, `src/infrastructure/*_adapter.rs` |
| **Offline JP / KR / ZH Romanization** | Built (v0.2) | Local Romaji (`kakasi`), Korean Revised Romanization, Chinese Pinyin (`pinyin`), `Both / Romaji / Orig` toggle | `src/infrastructure/romanizer_adapter.rs` |
| **Topmost Fullscreen Priority** | Built (v0.2) | `WS_EX_LAYERED \| WS_EX_TOPMOST \| WS_EX_NOACTIVATE` + 1s watchdog; floats over fullscreen browsers & borderless games without stealing focus | `src/presentation/window.rs` |
| **Komo-Style Island Layout (`720 × 280`)** | Built (v0.3) | Top tab bar (`♪ Music` + `Subtitles (Soon)`), right-aligned controls (`Romaji`, `-`/`+` offset, `Pin`, `×`), side-by-side Player (`92×92` art + controls) & rolling karaoke Lyrics | `src/presentation/renderer.rs` |
| **Realtime Video Subtitles / Captions** | Incoming (v0.4) | Live captions/subtitles for YouTube, streams, and local videos inside the island or floating subtitle strip | *Planned* |

---

## 2 · Island UI & Layout (Komo-Inspired)

Auri adopts the **Komo Island** spatial model while staying strictly focused on **Music + Lyrics** (and later **Video Subtitles**):

### Closed Pill (Top-Center)
- **Idle Pill (`210 × 40`)**: Minimal obsidian capsule with pulsing status dot and brand label.
- **Live Music Pill (`520 × 58`)**: Rounded album art on the left, realtime word-by-word karaoke lyric + Romaji/Pinyin in the center, and a 4-bar equalizer on the right tinted to the album cover's dominant color.

### Expanded Island (`720 × 280` Komo-Style Wide Frame)
- **Top Bar**: Feature tabs (currently `Music`, later `Subtitles` + `Quick Settings`) with Pin (`Pin` / auto-collapse) and Close (`×`) pinned to the right end.
- **Player Appearances (Planned Looks)**:
  1. **Side-by-Side (Default Komo Look)**: Left column = large album art, track title/artist, progress bar & transport controls; Right column = rolling synced karaoke lyrics + Romaji (falls back to clean empty state if no lyrics exist).
  2. **Lyrics Stage**: Centered rolling multi-line karaoke lyrics with compact header & bottom transport bar (current v0.2 layout).
  3. **Compact Player**: Album art, title/artist, progress bar, and transport controls without lyrics.
- **Detached Lyrics / Subtitle Bar (Planned)**: Optional standalone floating strip for singing along or watching fullscreen videos.

---

## 3 · Incoming Feature — Realtime Video Subtitles / Captions

Planned next major milestone after finalizing the Komo-style Music UI:
- **Goal**: Display live, low-latency subtitles/captions in the Dynamic Island (or a bottom/top subtitle pill) while watching videos in Chrome, Edge, YouTube, Twitch, or local media players.
- **Planned Approach (Lightweight-First)**:
  - Capture system audio via **Windows WASAPI Loopback** (zero virtual audio cable required) or hook into **Windows Live Captions** when available.
  - Optional lightweight local speech-to-text (e.g., quantized Whisper tiny/base via `whisper-rs` only when enabled, keeping idle RAM near zero when unused).
  - Reuse the existing **offline JP/KR/ZH Romanizer** (`src/infrastructure/romanizer_adapter.rs`) so Japanese/Korean/Chinese videos can also display singable/readable Romaji/Pinyin captions.

---

## 4 · Tech Stack & Clean Architecture

Built for **minimum RAM, minimum CPU, and instant startup** on low-end / 2010-era Windows hardware:
- **Language & UI**: Pure Rust + **Win32 + Direct2D + DirectWrite** (`UpdateLayeredWindow`, zero WebView2, zero Chromium, zero Node.js, zero `tokio`).
- **Footprint**: ~**5 MB** standalone `.exe`, ~**8–15 MB RAM**, adaptive **15 ms** (playing/animating) / **250 ms** (idle/paused) render timer using CPU software Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`).

### Layer Structure (`src/`)
Dependency rule points strictly inward: `domain` ← `application` ← `infrastructure` & `presentation`.

| Layer | Files | Responsibility |
| --- | --- | --- |
| **Domain** | `src/domain/mod.rs`, `src/domain/lrc.rs` | Pure entities (`MediaState`, `LyricLine`, `TrackLyrics`, `AppSettings`), LRC/word-timing parser, language detection, port traits |
| **Application** | `src/application/mod.rs` | `AppServices` orchestrating media polling, LRCLIB exact + search fallback, romanization, and per-track caching |
| **Infrastructure** | `src/infrastructure/smtc_adapter.rs`, `lrclib_adapter.rs`, `romanizer_adapter.rs`, `settings_store.rs` | WinRT SMTC + 48×48 album art/color extraction, blocking `ureq` LRCLIB client, offline JP/KR/ZH romanizers, JSON settings I/O |
| **Presentation** | `src/presentation/renderer.rs`, `window.rs`, `src/main.rs` | Direct2D/DirectWrite Dynamic Island renderer, layered topmost non-activating Win32 window, composition root |

---

## 5 · Data & Storage

### Settings File
- **Path**: `%APPDATA%\Auri\settings.json`
- **Owner**: `src/infrastructure/settings_store.rs` (parsed into `AppSettings` in `src/domain/mod.rs`).

### Settings Keys

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `romaji_mode` | `"Both" \| "Romaji" \| "Original"` | `"Both"` | Controls whether original lyrics, JP/KR/ZH romanization, or both are shown |
| `pinned_expanded` | `bool` | `false` | Keeps the island expanded instead of auto-collapsing on mouse leave |
| `lyrics_choices` | map | `{}` | Lyrics source picked per song with Settings → Lyrics → "Wrong lyrics? Try next"; "Auto" removes it |
| `offset_ms` | `i64` | `0` | Global lyrics timing offset in milliseconds (`-3000` to `+3000`, step `200`) |

### Planned Settings Keys (v0.3–v0.4)
- `player_layout`: `"side_by_side" | "lyrics_stage" | "compact"`
- `auto_accent`: `bool` (album-art adaptive accent color)
- `subtitles_enabled`: `bool` (toggle incoming realtime video captions)

---

## 6 · Spotify Bridge (optional)

A [Spicetify](https://spicetify.app) extension (`spicetify/auri.js`) posts Spotify's own line-synced lyrics for the playing track to `http://127.0.0.1:47921/lyrics`. The listener (`src/infrastructure/spotify_bridge.rs`) is bound to loopback and accepts only Spotify's web origin. While lyrics for the playing Spotify track have arrived, the whole island shows them, unless an online source whose line times agree with Spotify's has real word timing or an intro that Spotify skips; otherwise the online providers are used.

The extension also posts Spotify's playback position to `/position` every second and on play/pause. While that is recent (3 s) and names the playing track, it replaces the position Windows reports.

Install once (Spotify restarts). After updating the script, copy it again and run `spicetify apply`:

```powershell
Copy-Item spicetify\auri.js "$(Split-Path (spicetify -c))\Extensions\"
```

```powershell
spicetify config extensions auri.js
```

```powershell
spicetify apply
```

---

## 7 · Build & Run

```powershell
# Run unit tests (LRC parser, language detection, position interpolation, JP/KR/ZH romanization)
cargo test

# Build optimized standalone executable (~5 MB)
cargo build --release

# Launch Auri
.\target\release\auri.exe
```
