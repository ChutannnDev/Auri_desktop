# Spotybuds Project Rules

Native Windows Dynamic Island for synced lyrics. Rust + Win32 + Direct2D + DirectWrite.
Features and layout: see `PROJECT_OVERVIEW.md`.

## 1. Minimalist design

- Every element must earn its place. If a control is rarely used, it goes in Settings, not the island.
- One accent color at a time. Dark neutral surface, no decoration that carries no information.
- The closed pill shows only what is needed at a glance: art, current line, playback state.
- Motion is short and functional (expand, collapse, lyric sweep).
- New settings need a good default. The app must work with Settings never opened.
- Text stays readable (sufficient contrast) and click targets stay at least 24 x 24 px.

## 2. Clean architecture

| Layer | Owns | May depend on |
| --- | --- | --- |
| `domain` | Entities, pure logic, port traits | nothing in this project |
| `application` | Use cases and orchestration | `domain` |
| `infrastructure` | SMTC, LRCLIB, romanizers, settings file | `domain` |
| `presentation` | Window, input, rendering | `application`, `domain` |
| `main.rs` | Wiring only (composition root) | everything |

- `presentation` never imports `infrastructure`. I/O is reached through a port.
- `domain` has no Windows, network or file system code. (`serde` derives are allowed.)
- Business rules (limits, steps, matching, timing) live in `domain` or `application`, not in event handlers.
- Add a trait only at an I/O boundary or where there are two real implementations.
- Pure logic gets unit tests.

## 3. Optimization

- Measure before and after any performance change (CPU, RAM, frame time, binary size).
- Budget: under 20 MB RAM, near 0% CPU when idle or paused, `.exe` about 5 MB.
- Never block the UI thread with network, disk or WinRT waits.
- Do no per-frame work that can be cached: no cloning of lyrics or album art, no recreating unchanged resources.
- Repaint only when something visible changed.
- A new dependency needs a reason that outweighs its size. No WebView, Electron or async runtime.

## 4. Always on top

- The island stays visible above other windows, including fullscreen apps and borderless fullscreen games.
- It never steals keyboard focus (`WS_EX_NOACTIVATE`, `SWP_NOACTIVATE`).
- Any new window or popup must keep these guarantees and must not hide behind the island or the foreground app.
- Platform limit: **exclusive fullscreen** games draw directly to the display, and a normal topmost window cannot be guaranteed to appear over them. Tell users to use borderless fullscreen.
- Do not inject into or hook game processes. Anti-cheat systems can ban the user for it.

## 5. Settings

- Stored in `%APPDATA%\Spotybuds\settings.json`.
- Every field has a default (`#[serde(default)]`), so adding one never wipes a user's existing settings.
- Values are validated and clamped when loaded, not only when changed in the UI.

## Known deviations (fix when touching the area)

None currently.

## Verify

```powershell
cargo test
```

```powershell
cargo build --release
```
