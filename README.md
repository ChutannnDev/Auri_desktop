<p align="center">
  <img src="assets/auri.png" width="96" alt="Auri Icon" />
</p>

# Auri

*Live lyrics and real-time subtitles, docked to your desktop.*

An ultra-lightweight, native Windows Dynamic Island overlay for realtime Spotify & media karaoke lyrics with offline Japanese, Korean, and Chinese romanization.

Built in **pure Rust + Win32 + Direct2D + DirectWrite** — no Electron, no WebView2, no Node.js, and no async runtime. Ships as a compact ~3.9 MB standalone executable (~3.5 MB installer).

---

## Features

- **Live Karaoke Lyrics**: Word-by-word and syllable-synced karaoke highlight with customizable effects (**Glow**, **Bounce**, **Sweep**, **Highlight**, **Line Focus**, **Line Fade**), interlude dots, backing vocals, and global + per-song timing offsets.
- **Accurate Romanization**: Morphological Japanese Romaji (**Lindera MeCab + on-demand IPADIC**), Korean Revised Romanization with phonological assimilation, and Chinese Pinyin with polyphone disambiguation — switchable between **Original (`文`)**, **Romaji only (`A`)**, and **Both (`文A`)**.
- **Living Album-Art UI**: Smoothly morphing island with **Animated** aurora & album-cover background, **Ambient**, or **Solid** styles, **Top / Bottom / Floating** (draggable) positioning, selectable **Player layouts**, **Closed pill** modes (**Lyrics**, **Karaoke**, **Minimal**), and interactive progress-bar seeking.
- **Zero-Focus Overlay**: Stays always-on-top without stealing keyboard focus (`WS_EX_NOACTIVATE`), with manual click-through lock (`Ctrl+Alt+L`), system tray menu, multi-monitor & per-monitor DPI support, and flexible **Startup** modes (**Off**, **On Windows**, or **When media plays**).
- **Multi-Source Lyrics**: Prioritizes Spotify's own synced lyrics via the optional **Spicetify** bridge, and queries **AMLL TTML DB**, **Kugou**, **NetEase**, **QQ Music**, **LRCLIB**, and **Musixmatch** in parallel with automatic accuracy/timing ranking and per-song source selection.

> **Fullscreen Note:** Auri stays visible over Borderless Fullscreen apps and games. Exclusive Fullscreen games draw directly to the display and are unsupported — switch games to **Borderless Fullscreen** to keep the island visible.

---

## Installation

### Option 1: Installer (Recommended)

1. Download `AuriSetup-1.2.0.exe` from Releases (or `dist\AuriSetup-1.2.0.exe`).
2. Run the installer — if **Spicetify** is installed, it offers to automatically copy `spicetify\auri.js` and run `spicetify apply`.
3. Launch **Auri** and play a song in **Spotify** (or enable **Any media player** in **Settings → Source**).

> **Windows SmartScreen Note:** Because Auri is an independent open-source app without a paid commercial code-signing certificate, Windows Defender SmartScreen may display *"Windows protected your PC / Unknown publisher"* when running the installer for the first time. Click **More info → Run anyway** to proceed, or build directly from source below.

### Option 2: Standalone Executable (Without Spicetify)

No Spotify mods or login required.

1. Download standalone `auri.exe` or build from source below.
2. Launch **Auri** — it sits quietly at the top of your screen and in the Windows system tray.
3. Play a song in **Spotify** (or enable **Any media player** in **Settings → Source**).

Auri reads playback via Windows SMTC and fetches synced karaoke lyrics from **AMLL TTML DB**, **Kugou**, **NetEase**, **QQ Music**, **LRCLIB**, and **Musixmatch**.

### Option 3: Manual Spicetify Bridge Setup

If you install the standalone `.exe` and want Spotify's own synced lyrics and exact playback clock directly from Spotify:

1. Copy [`spicetify/auri.js`](spicetify/auri.js) into your Spicetify extensions folder:
   ```powershell
   Copy-Item .\spicetify\auri.js "$env:APPDATA\spicetify\Extensions\auri.js"
   ```
2. Register and apply the extension:
   ```powershell
   spicetify config extensions auri.js
   spicetify apply
   ```
3. Launch `auri.exe`. When Spotify + Spicetify are running, Auri prioritizes the live Spotify bridge and falls back to online sources whenever needed.

---

## Building from Source

**Requirements:** Windows 10/11, [Rust](https://rustup.rs/) (MSVC toolchain), and Visual Studio Build Tools (C++ workload).

```powershell
git clone https://github.com/Chutannn/Auri_desktop.git
cd Auri_desktop
cargo build --release
```

The standalone binary is built at `target\release\auri.exe`.

Run unit tests:
```powershell
cargo test
```

---

## Startup & Controls

- **Startup modes** (**Settings → Behavior → Startup**):
  - **Off**: Manual launch only.
  - **On Windows**: Launches Auri immediately at Windows login.
  - **When media plays**: Runs a lightweight headless background watcher (`auri.exe --watch`, no window or tray icon) that launches Auri whenever Spotify opens or media starts playing while Auri is not running.
- **Click or hover pill**: Expand / collapse the island (default: **Click**, configurable in **Settings → Behavior**).
- **Drag island (Floating mode)**: Click and drag to reposition anywhere across monitors.
- **Click or drag progress bar**: Seek playback directly from the expanded island.
- **`Ctrl + Alt + L`**: Toggle click-through lock (**Locked** / **Clickable**), persisted across restarts.
- **`文` / `A` / `文A` button**: Cycle **Original**, **Romaji only**, and **Both**.
- **System tray icon**: Open **Settings**, toggle **Click-through**, or **Quit Auri**.
- **Settings file**: Saved automatically to `%APPDATA%\Auri\settings.json`.
- **Error log**: Written to `%APPDATA%\Auri\auri.log`.
