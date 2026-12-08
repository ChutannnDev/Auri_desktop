<p align="center">
  <img src="assets/auri.png" width="96" alt="Auri Icon" />
</p>

# Auri

*Live lyrics and real-time subtitles, docked to your desktop.*

An ultra-lightweight, native Windows Dynamic Island overlay for realtime Spotify karaoke lyrics with offline Japanese, Korean, and Chinese romanization.

Built in **pure Rust + Win32 + Direct2D + DirectWrite** — no Electron, no WebView2, no Node.js, and no async runtime. Ships as a single ~5 MB standalone executable.

---

## Features

- **Live Karaoke Lyrics**: Word-by-word and syllable-synced karaoke highlight with customizable effects (**Glow**, **Sweep**, **Fade**).
- **Offline Romanization**: Automatic offline Romaji (Japanese), Romanized Korean, and Pinyin (Chinese) — switchable between **Original (`文`)**, **Romaji only (`A`)**, and **Both (`文A`)**.
- **Living Album-Art UI**: Smoothly morphing island with **Animated** rotating album-cover background, **Ambient**, or **Solid** styles, **Top / Bottom / Floating** (draggable) positioning, selectable **Player layouts**, and **Closed pill** modes.
- **Zero-Focus Overlay**: Stays always-on-top without stealing keyboard focus (`WS_EX_NOACTIVATE`), with manual click-through lock (`Ctrl+Alt+L`), system tray menu, multi-monitor & per-monitor DPI support, and optional start with Windows.
- **Multi-Source Lyrics**: Works out of the box with **AMLL TTML DB**, **LRCLIB**, **NetEase**, and **Kugou** — or pairs with an optional **Spicetify** bridge.

> **Fullscreen Note:** Auri stays visible over Borderless Fullscreen apps and games. Exclusive Fullscreen games draw directly to the display and are unsupported — switch games to **Borderless Fullscreen** to keep the island visible.

---

## Installation

### Option 1: Without Spicetify (Standalone — Default)

No Spotify mods or login required.

1. Download `AuriSetup.exe` (or standalone `auri.exe`) from Releases, or build from source below.
2. Launch **Auri** — it sits quietly at the top of your screen and in the Windows system tray.
3. Play a song in **Spotify** (or enable **Any media player** in **Settings → Source**).

Auri automatically reads playback via Windows SMTC and fetches synced karaoke lyrics from AMLL TTML DB, LRCLIB, NetEase, and Kugou.

---

### Option 2: With Spicetify (Optional Bridge)

If you use **Spicetify**, you can install the lightweight bridge extension so Auri receives Spotify's own line-synced lyrics and exact playback timing directly from Spotify. It does not read lyrics from other Spicetify extensions such as Spicy Lyrics.

1. Copy [`spicetify/auri.js`](spicetify/auri.js) into your Spicetify extensions folder:
   ```powershell
   Copy-Item .\spicetify\auri.js "$env:APPDATA\spicetify\Extensions\auri.js"
   ```
2. Register and apply the extension:
   ```powershell
   spicetify config extensions auri.js
   spicetify apply
   ```
3. Launch `auri.exe`. When Spotify + Spicetify are running, Auri automatically uses the live bridge and falls back to built-in sources whenever the bridge is inactive.

---

## Building from Source

**Requirements:** Windows 10/11, [Rust](https://rustup.rs/) (MSVC toolchain), and Visual Studio Build Tools (C++ workload).

```powershell
git clone <your-repo-url>
cd auri
cargo build --release
```

The standalone binary is built at `target\release\auri.exe`.

Run unit tests:
```powershell
cargo test
```

---

## Controls & Shortcuts

- **Click or hover pill**: Expand / collapse the island (default: **Click**, configurable in **Settings → Behavior**).
- **Drag island (Floating mode)**: Click and drag to reposition anywhere across monitors.
- **Click progress bar**: Seek playback directly from the expanded island.
- **`Ctrl + Alt + L`**: Toggle click-through lock (**Locked** / **Clickable**), persisted across restarts.
- **`文` / `A` / `文A` button**: Cycle **Original**, **Romaji only**, and **Both**.
- **System tray icon**: Open **Settings**, toggle **Click-through**, or **Quit Auri**.
- **Settings file**: Saved automatically to `%APPDATA%\Auri\settings.json`.
- **Error log**: Written to `%APPDATA%\Auri\auri.log`.
