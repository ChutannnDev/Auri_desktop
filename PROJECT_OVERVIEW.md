# Auri — Project Overview

> Ultra-lightweight native Windows Dynamic Island for **Spotify & media synced lyrics** (with offline JP/KR/ZH romanization) and upcoming **realtime video subtitles/captions**, inspired by **Komo Island's** layout and built in **Pure Rust (Win32 + Direct2D + DirectWrite)** so it runs effortlessly even on low-end PCs.

---

## 1 · Feature Status

| Feature | Status | Scope / Notes | Module |
| --- | --- | --- | --- |
| **Music Player (Spotify / SMTC)** | Built | Zero-login Windows SMTC detection, album art, adaptive accent color, Prev / Play-Pause / Next, click & drag progress-bar seeking | `src/infrastructure/smtc_adapter.rs` |
| **Realtime Synced Lyrics (Karaoke)** | Built | Prioritizes Spotify's own lyrics via the Spicetify bridge in Auto mode; otherwise queries AMLL TTML DB, Kugou (KRC), NetEase (YRC/LRC), QQ Music, LRCLIB, and Musixmatch in parallel; ranked by sync/instrumental, title match, non-conflicting timing, word/syllable timing, lyric accuracy, artist match, non-credit content, cross-source support, word splitting, and provider tie-breaker; global (`-10s`..`+10s`) and per-song (`-10s`..`+10s`) offsets | `src/domain/matching.rs`, `src/domain/lrc.rs`, `src/domain/ttml.rs`, `src/infrastructure/*_adapter.rs` |
| **Offline JP / KR / ZH Romanization** | Built | Context-aware Japanese lyric kanji/particle romaji (`kakasi` + lyric disambiguation), Korean Revised Romanization with phonological assimilation (liaison, nasalization, liquidization, aspiration, palatalization), Chinese Pinyin with polyphone (多音字) disambiguation, per-word provider romaji validation/patching, `Both / Romaji / Orig` toggle | `src/infrastructure/romanizer_adapter.rs`, `src/domain/lrc.rs` |
| **Topmost Fullscreen Priority** | Built | `WS_EX_LAYERED \| WS_EX_TOPMOST \| WS_EX_NOACTIVATE` + 1s watchdog; floats over fullscreen browsers & borderless games without stealing focus; `Ctrl+Alt+L` click-through lock | `src/presentation/window.rs` |
| **Komo-Style Island & Settings UI** | Built | Closed pill (`Lyrics`, `Title`, `Minimal`) + Expanded island (`Side-by-Side`, `Lyrics Stage`, `Compact`), `Animated` / `Ambient` / `Solid` backgrounds, `Top` / `Bottom` / `Floating` positions, resizable borderless Settings window with interactive sliders & tooltips | `src/presentation/renderer.rs`, `src/presentation/settings_window.rs`, `src/presentation/monitors.rs`, `src/presentation/tray.rs` |
| **Flexible Startup & Media Watcher** | Built | `Off`, `On Windows`, and `When media plays` (headless `auri.exe --watch` launcher that starts Auri whenever Spotify opens or media plays) | `src/infrastructure/startup_registry.rs`, `src/infrastructure/single_instance.rs` |
| **Local & Custom TTML Lyrics Library** | Planned | Hybrid per-word calibrated `.ttml` library: on-demand local folder (`%APPDATA%\Auri\lyrics\`) + optional GitHub repo (`auri-lyrics-db`) with `index.jsonl` fetch on-demand and Python forced-alignment generator (`tools/make_ttml.py`) | *Planned* |
| **Realtime Video Subtitles / Captions** | Planned | Live captions/subtitles for YouTube, streams, and local videos inside the island or floating subtitle strip | *Planned* |

---

## 2 · Island UI & Layout (Komo-Inspired)

Auri adopts the **Komo Island** spatial model with scalable sizing (`50%`–`250%`), opacity (`0%`–`100%`), and multi-monitor positioning (`Top`, `Bottom`, `Floating`):

### Closed Pill
- **Idle Pill**: Minimal capsule with status indicator and brand label (or hidden when **Hide when nothing plays** is enabled).
- **Live Music Pill**: Selectable closed pill style (**Lyrics**, **Title**, or **Minimal**), rounded album art, realtime word-by-word karaoke lyric + Romaji/Pinyin, and a 4-bar equalizer (freezes cleanly when paused).

### Expanded Island
- **Header Controls**: Track/status tabs and right-aligned controls (**Romaji** mode, **Pin**, **Settings**, **Close**).
- **Player Layouts**:
  1. **Side-by-Side (Default)**: Left column = album art, track title/artist, interactive progress bar & transport controls; Right column = rolling synced karaoke lyrics + Romaji.
  2. **Lyrics Stage**: Centered rolling multi-line karaoke lyrics with compact header & bottom transport bar.
  3. **Compact Player**: Album art, title/artist, progress bar, and transport controls without lyrics.

---

## 3 · Incoming Features

### A. Local & Custom TTML Lyrics Library (Per-Word Calibrated Live Lyrics)
Planned hybrid system for high-precision per-word karaoke timing without bloating the installer or runtime footprint:
- **Hybrid Architecture**:
  1. **Local Folder (`%APPDATA%\Auri\lyrics\`) — Highest Priority**: On-demand lookup (`< 1 ms`, `~0 MB` idle RAM) matching `Artist - Title.ttml` / `.lrc`. Ideal for personal collections and instant local testing before publishing.
  2. **Custom GitHub TTML DB (`auri-lyrics-db`) — On-Demand Fetch**: Public GitHub repository storing calibrated `.ttml` files plus a lightweight `index.jsonl` (~100 KB per 1,000 songs). Auri downloads only the single `.ttml` for the playing track via `raw.githubusercontent.com` / `cdn.jsdelivr.net` and caches it locally — keeping the installer small (~4.5 MB) while delivering new/updated timings to all users automatically without app updates.
- **Source Priority**: `Local Folder` → `Custom GitHub TTML DB` → `Spotify Bridge (Spicetify) & Online Sources (AMLL, Kugou, NetEase, QQ Music, LRCLIB, Musixmatch)`.
- **TTML Format**: Standard AMLL-compatible `.ttml` (`src/domain/ttml.rs`) with `<p begin end>`, per-word `<span begin end>`, optional `<span ttm:role="x-roman">`, and `<span ttm:role="x-bg">`.
- **Per-Word Calibration Workflow (`tools/make_ttml.py`)**:
  - Input: audio file (`.mp3` / `.wav` / `.flac`) + lyrics text (`.txt`).
  - Optional vocal separation (`demucs`) for dense instrumentals → word-level forced alignment (`stable-ts` / Whisper, supporting JP/KR/EN/ID/ZH) → automatic export to Auri-compatible `.ttml` → optional fine-tuning in AMLL TTML Tool.
- **Footprint**: 1 `.ttml` ≈ 5–25 KB (1,000 songs ≈ 10–25 MB on disk; `< 1 ms` parse in Rust; zero startup scan of file contents).
- **Rollout Phases**:
  1. **Phase 1**: Python forced-alignment TTML generator (`tools/make_ttml.py`).
  2. **Phase 2**: Local Lyrics Adapter (`%APPDATA%\Auri\lyrics\`) + Settings folder shortcut.
  3. **Phase 3**: Custom GitHub TTML DB Adapter (`index.jsonl` + on-demand `.ttml` fetch & local cache).

### B. Realtime Video Subtitles / Captions
Planned next major milestone:
- **Goal**: Display live, low-latency subtitles/captions in the Dynamic Island (or a bottom/top subtitle pill) while watching videos in Chrome, Edge, YouTube, Twitch, or local media players.
- **Planned Approach (Lightweight-First)**:
  - Capture system audio via **Windows WASAPI Loopback** (zero virtual audio cable required) or hook into **Windows Live Captions** when available.
  - Optional lightweight local speech-to-text (e.g., quantized Whisper tiny/base via `whisper-rs` only when enabled, keeping idle RAM near zero when unused).
  - Reuse the existing **offline JP/KR/ZH Romanizer** (`src/infrastructure/romanizer_adapter.rs`) so Japanese/Korean/Chinese videos can also display singable/readable Romaji/Pinyin captions.

---

## 4 · Tech Stack & Clean Architecture

Built for **minimum RAM, minimum CPU, and instant startup**:
- **Language & UI**: Pure Rust + **Win32 + Direct2D + DirectWrite** (`UpdateLayeredWindow`, zero WebView2, zero Chromium, zero Node.js, zero `tokio`).
- **Footprint**: ~**5.3 MB** standalone `.exe`, adaptive **15 ms** (playing/animating) / **250 ms** (idle/paused) render timer using CPU software Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`).

### Layer Structure (`src/`)
Dependency rule points strictly inward: `domain` ← `application` ← `infrastructure` & `presentation`.

| Layer | Files | Responsibility |
| --- | --- | --- |
| **Domain** | `src/domain/mod.rs`, `src/domain/lrc.rs`, `src/domain/ttml.rs`, `src/domain/matching.rs` | Pure entities (`MediaState`, `LyricLine`, `TrackLyrics`, `AppSettings`, `StartupMode`), LRC/KRC/YRC & TTML parsers, language detection, lyrics ranking/matching, port traits |
| **Application** | `src/application/mod.rs` | `AppServices` orchestrating media polling, Spotify bridge clock/lyrics priority, parallel online provider resolution, romanization, and per-track caching |
| **Infrastructure** | `src/infrastructure/{smtc_adapter,spotify_bridge,amll_adapter,kugou_adapter,netease_adapter,qqmusic_adapter,lrclib_adapter,musixmatch_adapter,romanizer_adapter,settings_store,single_instance,startup_registry,error_log,update_check}.rs` | WinRT SMTC + album art/color extraction, loopback Spicetify HTTP bridge, 6 parallel blocking `ureq` lyrics adapters, offline JP/KR/ZH romanizers, JSON settings I/O, single-instance mutex + headless `--watch` startup launcher |
| **Presentation** | `src/presentation/{renderer,settings_window,window,monitors,tray}.rs`, `src/main.rs` | Direct2D/DirectWrite Dynamic Island & Settings window renderers, layered topmost non-activating Win32 window, monitor/DPI helpers, system tray icon, composition root |

---

## 5 · Data & Storage

### Settings File
- **Path**: `%APPDATA%\Auri\settings.json`
- **Owner**: `src/infrastructure/settings_store.rs` (parsed into `AppSettings` in `src/domain/mod.rs`).

### Settings Keys

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `startup_mode` | `"Off" \| "AtLogin" \| "WhenMediaPlays"` | `"Off"` | Controls Windows login launch (`On Windows`) or headless `--watch` launcher (`When media plays`) |
| `expand_trigger` | `"Hover" \| "Click"` | `"Click"` | How the closed pill expands |
| `hide_when_idle` | `bool` | `false` | Hides the island when no media is playing |
| `click_through` | `bool` | `false` | Click-through lock (`Ctrl+Alt+L`) |
| `pinned_expanded` | `bool` | `false` | Keeps the island expanded instead of auto-collapsing |
| `monitor_index` | `usize` | `0` | Target monitor index |
| `island_position` | `"Left" \| "Center" \| "Right" \| "BottomLeft" \| "BottomCenter" \| "BottomRight" \| "Floating"` | `"Center"` | Island placement (plus `floating_pos` when `Floating`) |
| `island_scale_pct` | `u32` | `100` | Island scale (`50`–`250`) |
| `opacity_pct` | `u32` | `100` | Window opacity (`0`–`100`) |
| `accent_mode` | `"AlbumArt" \| "Preset(usize)"` | `"AlbumArt"` | Adaptive album-art accent or preset color |
| `bg_effect` | `"Animated" \| "Ambient" \| "Solid"` | `"Animated"` | Island background visual style |
| `player_layout` | `"SideBySide" \| "LyricsStage" \| "Compact"` | `"SideBySide"` | Expanded island layout |
| `pill_style` | `"Lyrics" \| "Title" \| "Minimal"` | `"Lyrics"` | Closed pill appearance |
| `romaji_mode` | `"Both" \| "Romaji" \| "Original"` | `"Both"` | Controls whether original lyrics, JP/KR/ZH romanization, or both are shown |
| `karaoke_effect` | `"Glow" \| "Sweep" \| "Fade"` | `"Glow"` | Active word highlight animation |
| `lyrics_font_px` | `u32` | `18` | Lyrics font size (`8`–`48`) |
| `offset_ms` | `i64` | `0` | Global lyrics timing offset in milliseconds (`-10000` to `+10000`) |
| `song_offsets` | map | `{}` | Per-song timing offsets in milliseconds (`-10000` to `+10000`) |
| `lyrics_choices` | map | `{}` | Per-song manual lyrics source override; `Auto` removes it |
| `media_source` | `"SpotifyOnly" \| "AnyPlayer"` | `"SpotifyOnly"` | Media detection scope |

---

## 6 · Spotify Bridge (Optional)

A [Spicetify](https://spicetify.app) extension (`spicetify/auri.js`) posts Spotify's own line-synced lyrics for the playing track to `http://127.0.0.1:47921/lyrics` and playback position to `/position`. The listener (`src/infrastructure/spotify_bridge.rs`) is bound to loopback (`127.0.0.1`) and accepts only Spotify's web origin (`https://xpui.app.spotify.com`).

- **Installer**: `installer/auri.iss` detects Spicetify automatically and installs + runs `spicetify apply` when selected.
- **Priority**: In **Auto** mode, active Spotify bridge lyrics are prioritized above online sources; if unavailable (or overridden in Settings → Lyrics), Auri falls back seamlessly to the 6 online providers.

---

## 7 · Build, Test & Installer

```powershell
# Run unit tests
cargo test

# Build release executable (output: target\release\auri.exe)
cargo build --release --target-dir C:\Github\auri_desktop\Auri_desktop\target

# Compile Inno Setup installer (output: dist\AuriSetup-1.1.0.exe)
& "C:\Users\A\AppData\Local\Programs\Inno Setup 6\ISCC.exe" /O"C:\Github\auri_desktop\Auri_desktop\dist" installer\auri.iss
```
