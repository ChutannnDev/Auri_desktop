use crate::application::AppServices;
use crate::domain::lrc::find_active_line_index;
use crate::domain::{
    AppSettings, ExpandTrigger, LyricsProviderPort, LyricsSource, MediaAction, MediaSessionPort,
    MediaSource, MediaState, PillStyle, RomajiMode, RomanizerPort, SettingsPort, StartupMode,
    StartupPort, TrackLyrics,
};
use crate::presentation::monitors::{
    enable_per_monitor_dpi, enumerate_monitors, get_monitor, monitor_for_point,
    overlaying_taskbar_top, resolve_floating_origin, resolve_island_origin,
};
use crate::presentation::renderer::{HitRegion, IslandRenderer, RenderSnapshot, UiAction};
use crate::presentation::settings_window::{
    invalidate_settings_if_open, open_or_focus_settings, SettingsCallbacks, SettingsSharedState,
    WM_APP_SETTINGS_CHANGED, WM_APP_TOGGLE_CLICK_THROUGH,
};
use crate::presentation::tray::{
    TrayIcon, IDM_TRAY_CLICK_THROUGH, IDM_TRAY_QUIT, IDM_TRAY_SETTINGS, WM_APP_TRAY,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, MOD_ALT,
    MOD_CONTROL, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetTimer, SetWindowLongW, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GWL_EXSTYLE, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_CAPTURECHANGED, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APP_WAKE: u32 = 0x8001;
const HOTKEY_CLICK_THROUGH: i32 = 1;
const DRAG_THRESHOLD_PX: i32 = 4;

const TIMER_FRAME: usize = 1;
const TIMER_TOPMOST: usize = 2;
const TIMER_HOVER_EXPAND: usize = 3;
const TIMER_HOVER_COLLAPSE: usize = 4;
const TIMER_TOOLTIP: usize = 5;
const TOOLTIP_DELAY_MS: u32 = 500;

struct SharedBackendState {
    media: Option<Arc<MediaState>>,
    track_key: String,
    anchor_ms: i64,
    anchor_instant: Instant,
    lyrics: Arc<TrackLyrics>,
    /// Lyrics pushed by Spotify for the playing track; shown instead of `lyrics` while present.
    bridge_lyrics: Option<Arc<TrackLyrics>>,
    loading_lyrics: bool,
    retry_after: Option<Instant>,
    media_source: MediaSource,
    lyrics_choices: HashMap<String, LyricsSource>,
    /// Sources that have lyrics for the playing track, for Settings to cycle through.
    lyrics_sources: Vec<LyricsSource>,
    /// Id of the newest lyrics request; only its result may change `lyrics`.
    lyrics_request: u64,
    dirty: bool,
}

/// One job for the lyrics worker.
struct LyricsRequest {
    id: u64,
    media: Arc<MediaState>,
    choice: Option<LyricsSource>,
    /// The track just started (or is retried), as opposed to a source change.
    song_start: bool,
}

/// The newest queued request, so skipped tracks are never fetched. A song start that a
/// later source change for the same track superseded still counts as one.
fn newest_request(first: LyricsRequest, rx: &mpsc::Receiver<LyricsRequest>) -> LyricsRequest {
    rx.try_iter().fold(first, |prev, next| {
        let same_track = prev.media.track_key() == next.media.track_key();
        LyricsRequest {
            song_start: next.song_start || (same_track && prev.song_start),
            ..next
        }
    })
}

impl Default for SharedBackendState {
    fn default() -> Self {
        Self {
            media: None,
            track_key: String::new(),
            anchor_ms: 0,
            anchor_instant: Instant::now(),
            lyrics: Arc::new(TrackLyrics::default()),
            bridge_lyrics: None,
            loading_lyrics: false,
            retry_after: None,
            media_source: MediaSource::SpotifyOnly,
            lyrics_choices: HashMap::new(),
            lyrics_sources: Vec::new(),
            lyrics_request: 0,
            dirty: true,
        }
    }
}

struct UiController {
    hwnd: HWND,
    _tray: TrayIcon,
    renderer: IslandRenderer,
    shared: Arc<Mutex<SharedBackendState>>,
    settings_shared: Arc<Mutex<SettingsSharedState>>,
    control_tx: mpsc::Sender<Option<MediaAction>>,
    save_settings: Box<dyn Fn(&AppSettings)>,
    _apply_startup: Box<dyn Fn(StartupMode)>,
    live_clock: Box<dyn Fn(&MediaState) -> Option<(i64, bool)>>,
    is_hovered: bool,
    tracking_mouse: bool,
    hovered_action: Option<UiAction>,
    tooltip_ready: bool,
    seeking_bar: Option<(f32, f32)>,
    seek_preview_ms: Option<i64>,
    hits: Vec<HitRegion>,
    anim_time_sec: f32,
    timer_ms: u32,
    morph_t: f32,
    last_active_idx: Option<usize>,
    lyric_slide_px: f32,
    last_tick_instant: Instant,
    is_visible: bool,
    taskbar_top: Option<i32>,
    last_origin: (i32, i32),
    last_size: (i32, i32),
    drag_pending: bool,
    drag_active: bool,
    drag_start_cursor: (i32, i32),
    drag_start_center: (i32, i32),
    dirty: bool,
}

thread_local! {
    static UI_STATE: RefCell<Option<UiController>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn seek_ms_from_x(x: f32, left: f32, right: f32, duration_ms: i64) -> i64 {
    if duration_ms <= 0 {
        return 0;
    }
    let span = (right - left).max(1.0);
    let t = ((x - left) / span).clamp(0.0, 1.0);
    ((t as f64) * (duration_ms as f64))
        .round()
        .clamp(0.0, duration_ms as f64) as i64
}

fn enforce_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn set_window_click_through(hwnd: HWND, enabled: bool) {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let new_style = if enabled {
            style | WS_EX_TRANSPARENT.0 as i32
        } else {
            style & !(WS_EX_TRANSPARENT.0 as i32)
        };
        let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, new_style);
    }
}

fn frame_timer_ms(is_morphing: bool, is_sliding: bool, is_playing: bool) -> u32 {
    if is_morphing || is_sliding || is_playing {
        15
    } else {
        250
    }
}

fn repaint_now(hwnd: HWND) {
    UI_STATE.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return;
        };
        let Some(ui) = borrow.as_mut() else {
            return;
        };

        let (media, lyrics, loading_lyrics, mut display_ms, mut is_playing, backend_dirty) = {
            let mut guard = ui.shared.lock().unwrap();
            let is_playing = guard.media.as_ref().map(|m| m.is_playing).unwrap_or(false);
            let display_ms = if is_playing {
                guard.anchor_ms + guard.anchor_instant.elapsed().as_millis() as i64
            } else {
                guard.anchor_ms
            };
            let bd = guard.dirty;
            guard.dirty = false;
            (
                guard.media.as_ref().map(Arc::clone),
                Arc::clone(guard.bridge_lyrics.as_ref().unwrap_or(&guard.lyrics)),
                guard.loading_lyrics && guard.bridge_lyrics.is_none(),
                display_ms,
                is_playing,
                bd,
            )
        };
        // Zero-latency realtime Spotify clock: read directly from the bridge on every frame.
        if ui.seek_preview_ms.is_none() {
            if let Some(m) = media.as_deref() {
                if let Some((live_ms, live_playing)) = (ui.live_clock)(m) {
                    display_ms = live_ms;
                    is_playing = live_playing;
                }
            }
        }

        let (settings, source_changed) = {
            let mut sg = ui.settings_shared.lock().unwrap();
            let want_title = media.as_ref().map_or("", |m| m.title.as_str());
            if sg.current_track_title != want_title {
                sg.current_track_title = want_title.to_string();
                sg.current_track_key = media.as_ref().map(|m| m.track_key()).unwrap_or_default();
            } else if media.is_none() && !sg.current_track_key.is_empty() {
                sg.current_track_key.clear();
            }
            let sources_changed = {
                let guard = ui.shared.lock().unwrap();
                if sg.lyrics_sources != guard.lyrics_sources {
                    sg.lyrics_sources = guard.lyrics_sources.clone();
                    true
                } else {
                    false
                }
            };
            let changed = sg.current_lyrics_source != lyrics.source || sources_changed;
            sg.current_lyrics_source = lyrics.source;
            (Arc::clone(&sg.settings), changed)
        };
        if source_changed {
            invalidate_settings_if_open();
        }

        let display_ms = ui.seek_preview_ms.unwrap_or(display_ms);
        let is_idle = media.is_none();
        let is_expanded = settings.pinned_expanded || ui.is_hovered || ui.seeking_bar.is_some();
        let should_hide = settings.should_hide_when_idle() && is_idle && !is_expanded;

        if should_hide {
            if ui.is_visible {
                ui.is_visible = false;
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            if ui.timer_ms != 0 {
                ui.timer_ms = 0;
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_FRAME);
                }
            }
            ui.dirty = false;
            return;
        } else if !ui.is_visible {
            ui.is_visible = true;
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            enforce_topmost(hwnd);
            ui.dirty = true;
        }

        let now = Instant::now();
        let dt = now.duration_since(ui.last_tick_instant).as_secs_f32().clamp(0.001, 0.05);
        ui.last_tick_instant = now;
        if is_playing {
            ui.anim_time_sec += dt;
        }

        let target_t = if is_expanded { 1.0f32 } else { 0.0f32 };
        let morph_speed = 1.0 - (-dt * 18.0).exp();
        let is_morphing = (target_t - ui.morph_t).abs() > 0.005;
        if is_morphing {
            ui.morph_t += (target_t - ui.morph_t) * morph_speed;
        } else {
            ui.morph_t = target_t;
        }

        // Lyric advance vertical slide transition (Apple Music / Spicy Lyrics spring glide)
        let track_key = media.as_ref().map(|m| m.track_key()).unwrap_or_default();
        let effective_ms = display_ms + settings.effective_offset_ms(&track_key);
        let cur_active = find_active_line_index(&lyrics.lines, effective_ms);
        if cur_active != ui.last_active_idx {
            if ui.last_active_idx.is_some() && cur_active.is_some() {
                ui.lyric_slide_px = 26.0;
            }
            ui.last_active_idx = cur_active;
            ui.dirty = true;
        }

        let is_sliding = ui.lyric_slide_px.abs() > 0.08;
        if is_sliding {
            ui.lyric_slide_px *= (-dt * 6.2).exp();
            if ui.lyric_slide_px.abs() <= 0.08 {
                ui.lyric_slide_px = 0.0;
            }
        }

        // Adaptive timer: 15ms (~64Hz Windows tick) while playing or animating (morph, slide,
        // waveform, bg effect, progress bar, lyric sweep); 250ms when paused or idle.
        let want_timer = frame_timer_ms(is_morphing, is_sliding, is_playing);
        if want_timer != ui.timer_ms {
            ui.timer_ms = want_timer;
            unsafe {
                let _ = SetTimer(hwnd, TIMER_FRAME, want_timer, None);
            }
        }

        // Follow an auto-hide taskbar, but never move the island out from under the cursor
        let at_bottom = settings.island_position.is_bottom();
        if at_bottom && !ui.tracking_mouse {
            let top = overlaying_taskbar_top(&get_monitor(settings.monitor_index).0);
            if top != ui.taskbar_top {
                ui.taskbar_top = top;
                ui.dirty = true;
            }
        }

        // Zero-idle CPU: skip D2D + UpdateLayeredWindow completely if nothing changed while paused/idle
        if !backend_dirty && !ui.dirty && !is_morphing && !is_sliding && !is_playing && !is_idle {
            return;
        }
        // Even when idle, redraw only when dirty or gently pulsing at 4fps
        ui.dirty = false;

        let is_floating = settings.island_position.is_floating();
        let monitors = if is_floating {
            enumerate_monitors()
        } else {
            Vec::new()
        };
        let (mut mon, _) = get_monitor(settings.monitor_index);
        if is_floating {
            if let Some((cx, cy)) = settings.floating_pos {
                mon = monitor_for_point(&monitors, &mon, cx, cy);
            }
        } else if let Some(top) = ui.taskbar_top.filter(|_| at_bottom) {
            mon.height = top - mon.top;
        }
        let scale = mon.dpi_scale * (settings.island_scale_pct as f32 / 100.0);

        let has_stacked_romaji = !lyrics.lines.is_empty()
            && lyrics.lines.iter().any(|l| l.romanized_text.is_some())
            && settings.romaji_mode == RomajiMode::Both;

        let closed_w = if is_idle {
            112.0
        } else {
            match settings.pill_style {
                PillStyle::Lyrics => 460.0,
                PillStyle::Karaoke => 560.0,
                PillStyle::MinimalArt => 260.0,
            }
        };
        let closed_h = if is_idle {
            34.0
        } else {
            match settings.pill_style {
                PillStyle::Lyrics => {
                    let has_backing = lyrics.lines.iter().any(|l| l.background.is_some());
                    match (has_stacked_romaji, has_backing) {
                        (true, true) => 66.0,
                        (true, false) | (false, true) => 52.0,
                        (false, false) => 44.0,
                    }
                }
                PillStyle::Karaoke => {
                    if has_stacked_romaji {
                        74.0
                    } else {
                        62.0
                    }
                }
                PillStyle::MinimalArt => 40.0,
            }
        };
        let closed_r = (closed_h * 0.5_f32).min(31.0);

        // Docked expanded: 580x192 body + 16px ears = 612x195.
        // Floating expanded: 580x192 rounded card + 1.5px pad on each side = 583x195.
        let exp_w = if is_floating { 583.0f32 } else { 612.0f32 };
        let exp_h = 195.0f32;
        let exp_r = if is_floating { 24.0f32 } else { 26.0f32 };

        let cur_w = closed_w + (exp_w - closed_w) * ui.morph_t;
        let cur_h = closed_h + (exp_h - closed_h) * ui.morph_t;
        let cur_r = closed_r + (exp_r - closed_r) * ui.morph_t;

        let cur_w_px = (cur_w * scale).round() as i32;
        let cur_h_px = (cur_h * scale).round() as i32;
        let (dst_x, dst_y) = if is_floating {
            resolve_floating_origin(&monitors, &mon, settings.floating_pos, cur_w_px, cur_h_px).0
        } else {
            let y_gap_px = ((6.0 * (1.0 - ui.morph_t)) * mon.dpi_scale).round() as i32;
            resolve_island_origin(&mon, settings.island_position, cur_w_px, cur_h_px, y_gap_px)
        };
        ui.last_origin = (dst_x, dst_y);
        ui.last_size = (cur_w_px, cur_h_px);

        let snap = RenderSnapshot {
            media: media.as_deref(),
            lyrics: &lyrics,
            loading_lyrics,
            display_ms,
            settings: &settings,
            is_expanded,
            morph_t: ui.morph_t,
            cur_w_px,
            cur_h_px,
            cur_radius_px: cur_r * scale,
            scale,
            dst_x,
            dst_y,
            lyric_slide_px: ui.lyric_slide_px,
            hovered_action: ui.hovered_action,
            show_tooltip: ui.tooltip_ready,
            seeking: ui.seeking_bar.is_some(),
            anim_time_sec: ui.anim_time_sec,
        };

        ui.hits = ui.renderer.render_to_window(hwnd, &snap);
    });
}

fn open_settings_window_now() {
    let args = UI_STATE.with(|c| {
        c.try_borrow()
            .ok()
            .and_then(|b| b.as_ref().map(|ui| (ui.hwnd, Arc::clone(&ui.settings_shared))))
    });
    if let Some((island_hwnd, shared_st)) = args {
        let cbs = SETTINGS_CALLBACKS_FACTORY.with(|f| f.borrow().as_ref().map(|make| make()));
        if let Some(real_cbs) = cbs {
            open_or_focus_settings(island_hwnd, shared_st, real_cbs);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_TRAY => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                let ct = UI_STATE.with(|c| {
                    c.try_borrow()
                        .ok()
                        .and_then(|b| b.as_ref().map(|ui| ui.settings_shared.lock().unwrap().click_through))
                });
                if let Some(ct) = ct {
                    // Release UI_STATE before TrackPopupMenu enters its modal message loop.
                    TrayIcon::show_context_menu(hwnd, ct);
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            match cmd {
                IDM_TRAY_SETTINGS => open_settings_window_now(),
                IDM_TRAY_CLICK_THROUGH => {
                    let _ = PostMessageW(hwnd, WM_APP_TOGGLE_CLICK_THROUGH, WPARAM(0), LPARAM(0));
                }
                IDM_TRAY_QUIT => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            // UpdateLayeredWindow / ShowWindow can synchronously dispatch WM_DPICHANGED while
            // repaint_now holds UI_STATE; defer to WM_APP_WAKE instead of re-entering RefCell.
            let borrowed = UI_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(ui) = b.as_mut() {
                        ui.dirty = true;
                    }
                    true
                } else {
                    false
                }
            });
            if borrowed {
                repaint_now(hwnd);
            } else {
                let _ = PostMessageW(hwnd, WM_APP_WAKE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_APP_WAKE => {
            let borrowed = UI_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(ui) = b.as_mut() {
                        ui.dirty = true;
                    }
                    true
                } else {
                    false
                }
            });
            if borrowed {
                repaint_now(hwnd);
            } else {
                let _ = PostMessageW(hwnd, WM_APP_WAKE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_APP_SETTINGS_CHANGED => {
            let borrowed = UI_STATE.with(|c| {
                if let Ok(mut b) = c.try_borrow_mut() {
                    if let Some(ui) = b.as_mut() {
                        let (src, choices) = {
                            let sg = ui.settings_shared.lock().unwrap();
                            (sg.settings.media_source, sg.settings.lyrics_choices.clone())
                        };
                        {
                            let mut backend = ui.shared.lock().unwrap();
                            backend.media_source = src;
                            backend.lyrics_choices = choices;
                        }
                        ui.dirty = true;
                    }
                    true
                } else {
                    false
                }
            });
            if borrowed {
                repaint_now(hwnd);
            } else {
                let _ = PostMessageW(hwnd, WM_APP_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_APP_TOGGLE_CLICK_THROUGH | WM_HOTKEY => {
            if msg == WM_APP_TOGGLE_CLICK_THROUGH || wparam.0 as i32 == HOTKEY_CLICK_THROUGH {
                let next_ct = UI_STATE.with(|c| {
                    let Ok(mut b) = c.try_borrow_mut() else {
                        return None;
                    };
                    let ui = b.as_mut()?;
                    let (next, saved_copy) = {
                        let mut sg = ui.settings_shared.lock().unwrap();
                        let next_ct = !sg.settings.click_through;
                        Arc::make_mut(&mut sg.settings).click_through = next_ct;
                        sg.click_through = next_ct;
                        (sg.click_through, Arc::clone(&sg.settings))
                    };
                    (ui.save_settings)(&saved_copy);
                    if next {
                        ui.is_hovered = false;
                        ui.hovered_action = None;
                        ui.dirty = true;
                    }
                    Some(next)
                });
                if let Some(next_ct) = next_ct {
                    set_window_click_through(hwnd, next_ct);
                    invalidate_settings_if_open();
                    repaint_now(hwnd);
                } else {
                    let _ = PostMessageW(hwnd, WM_APP_TOGGLE_CLICK_THROUGH, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_FRAME => repaint_now(hwnd),
                TIMER_TOPMOST => enforce_topmost(hwnd),
                TIMER_HOVER_EXPAND => {
                    let _ = KillTimer(hwnd, TIMER_HOVER_EXPAND);
                    UI_STATE.with(|c| {
                        if let Ok(mut b) = c.try_borrow_mut() {
                            if let Some(ui) = b.as_mut() {
                                ui.is_hovered = true;
                                ui.dirty = true;
                            }
                        }
                    });
                    repaint_now(hwnd);
                }
                TIMER_HOVER_COLLAPSE => {
                    let _ = KillTimer(hwnd, TIMER_HOVER_COLLAPSE);
                    let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                    UI_STATE.with(|c| {
                        if let Ok(mut b) = c.try_borrow_mut() {
                            if let Some(ui) = b.as_mut() {
                                ui.is_hovered = false;
                                ui.hovered_action = None;
                                ui.tooltip_ready = false;
                                ui.dirty = true;
                            }
                        }
                    });
                    repaint_now(hwnd);
                }
                TIMER_TOOLTIP => {
                    let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                    let mut show = false;
                    UI_STATE.with(|c| {
                        if let Ok(mut b) = c.try_borrow_mut() {
                            if let Some(ui) = b.as_mut() {
                                if ui
                                    .hovered_action
                                    .is_some_and(|a| a != UiAction::SeekBar)
                                {
                                    ui.tooltip_ready = true;
                                    ui.dirty = true;
                                    show = true;
                                }
                            }
                        }
                    });
                    if show {
                        repaint_now(hwnd);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut need_repaint = false;

            UI_STATE.with(|c| {
                let Ok(mut b) = c.try_borrow_mut() else {
                    return;
                };
                if let Some(ui) = b.as_mut() {
                    if let Some((bar_l, bar_r)) = ui.seeking_bar {
                        let _ = KillTimer(hwnd, TIMER_HOVER_COLLAPSE);
                        let dur_ms = ui
                            .shared
                            .lock()
                            .unwrap()
                            .media
                            .as_ref()
                            .map(|m| m.duration_ms)
                            .unwrap_or(0);
                        let next_ms = seek_ms_from_x(x, bar_l, bar_r, dur_ms);
                        if ui.seek_preview_ms != Some(next_ms) {
                            ui.seek_preview_ms = Some(next_ms);
                            ui.dirty = true;
                            need_repaint = true;
                        }
                        return;
                    }
                    if ui.drag_pending || ui.drag_active {
                        let mut pt = POINT::default();
                        if GetCursorPos(&mut pt).is_ok() {
                            let dx = pt.x - ui.drag_start_cursor.0;
                            let dy = pt.y - ui.drag_start_cursor.1;
                            if !ui.drag_active
                                && (dx.abs() >= DRAG_THRESHOLD_PX
                                    || dy.abs() >= DRAG_THRESHOLD_PX)
                            {
                                ui.drag_active = true;
                                ui.hovered_action = None;
                            }
                            if ui.drag_active {
                                let raw_cx = ui.drag_start_center.0 + dx;
                                let raw_cy = ui.drag_start_center.1 + dy;
                                let mut sg = ui.settings_shared.lock().unwrap();
                                let mons = enumerate_monitors();
                                let fallback = get_monitor(sg.settings.monitor_index).0;
                                let m = monitor_for_point(&mons, &fallback, raw_cx, raw_cy);
                                let half_w = ui.last_size.0 / 2;
                                let half_h = ui.last_size.1 / 2;
                                let cx = raw_cx.clamp(
                                    m.left + half_w,
                                    (m.left + m.width - half_w).max(m.left + half_w),
                                );
                                let cy = raw_cy.clamp(
                                    m.top + half_h,
                                    (m.top + m.height - half_h).max(m.top + half_h),
                                );
                                Arc::make_mut(&mut sg.settings).floating_pos = Some((cx, cy));
                                ui.dirty = true;
                                need_repaint = true;
                            }
                        }
                        return;
                    }

                    if !ui.tracking_mouse {
                        ui.tracking_mouse = true;
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    let _ = KillTimer(hwnd, TIMER_HOVER_COLLAPSE);
                    let sg = ui.settings_shared.lock().unwrap();
                    if sg.settings.expand_trigger == ExpandTrigger::Hover
                        && !ui.is_hovered
                        && !sg.settings.pinned_expanded
                    {
                        let _ = SetTimer(hwnd, TIMER_HOVER_EXPAND, 150, None);
                    }
                    let new_hov = ui
                        .hits
                        .iter()
                        .find(|h| h.contains(x, y))
                        .map(|h| h.action);
                    if new_hov != ui.hovered_action {
                        ui.hovered_action = new_hov;
                        ui.tooltip_ready = false;
                        let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                        if new_hov.is_some_and(|a| a != UiAction::SeekBar) {
                            let _ = SetTimer(hwnd, TIMER_TOOLTIP, TOOLTIP_DELAY_MS, None);
                        }
                        ui.dirty = true;
                        need_repaint = true;
                    }
                }
            });

            if need_repaint {
                repaint_now(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let _ = KillTimer(hwnd, TIMER_HOVER_EXPAND);
            UI_STATE.with(|c| {
                let Ok(mut b) = c.try_borrow_mut() else {
                    return;
                };
                if let Some(ui) = b.as_mut() {
                    ui.tracking_mouse = false;
                    if ui.drag_pending || ui.drag_active || ui.seeking_bar.is_some() {
                        return;
                    }
                    let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                    ui.hovered_action = None;
                    ui.tooltip_ready = false;
                    let pinned = ui.settings_shared.lock().unwrap().settings.pinned_expanded;
                    if !pinned {
                        let _ = SetTimer(hwnd, TIMER_HOVER_COLLAPSE, 300, None);
                    }
                    ui.dirty = true;
                }
            });
            repaint_now(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut open_settings_args: Option<(
                HWND,
                Arc<Mutex<SettingsSharedState>>,
                SettingsCallbacks,
            )> = None;
            let mut should_close = false;
            let mut changed = false;
            let mut begin_capture = false;

            UI_STATE.with(|c| {
                let Ok(mut b) = c.try_borrow_mut() else {
                    return;
                };
                if let Some(ui) = b.as_mut() {
                    let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                    ui.tooltip_ready = false;
                    let (pinned, is_floating) = {
                        let sg = ui.settings_shared.lock().unwrap();
                        (
                            sg.settings.pinned_expanded,
                            sg.settings.island_position.is_floating(),
                        )
                    };
                    let is_expanded = pinned || ui.is_hovered;
                    if !is_expanded {
                        let _ = KillTimer(hwnd, TIMER_HOVER_EXPAND);
                        if is_floating {
                            let mut pt = POINT::default();
                            if GetCursorPos(&mut pt).is_ok() {
                                ui.drag_pending = true;
                                ui.drag_active = false;
                                ui.drag_start_cursor = (pt.x, pt.y);
                                ui.drag_start_center = (
                                    ui.last_origin.0 + ui.last_size.0 / 2,
                                    ui.last_origin.1 + ui.last_size.1 / 2,
                                );
                                begin_capture = true;
                                return;
                            }
                        }
                        ui.is_hovered = true;
                        ui.dirty = true;
                        changed = true;
                        return;
                    }

                    if let Some(hit) = ui.hits.iter().find(|h| h.contains(x, y)) {
                        match hit.action {
                            UiAction::Prev => {
                                let _ = ui.control_tx.send(Some(MediaAction::Prev));
                            }
                            UiAction::TogglePlay => {
                                let _ = ui.control_tx.send(Some(MediaAction::Toggle));
                            }
                            UiAction::Next => {
                                let _ = ui.control_tx.send(Some(MediaAction::Next));
                            }
                            UiAction::SeekBar => {
                                let dur_ms = ui
                                    .shared
                                    .lock()
                                    .unwrap()
                                    .media
                                    .as_ref()
                                    .map(|m| m.duration_ms)
                                    .unwrap_or(0);
                                if dur_ms > 0 {
                                    ui.seeking_bar = Some((hit.left, hit.right));
                                    ui.seek_preview_ms =
                                        Some(seek_ms_from_x(x, hit.left, hit.right, dur_ms));
                                    ui.dirty = true;
                                    changed = true;
                                    begin_capture = true;
                                }
                            }
                            UiAction::CycleRomaji => {
                                let snapshot = {
                                    let mut sg = ui.settings_shared.lock().unwrap();
                                    let next_mode = sg.settings.romaji_mode.cycle();
                                    Arc::make_mut(&mut sg.settings).romaji_mode = next_mode;
                                    Arc::clone(&sg.settings)
                                };
                                (ui.save_settings)(&snapshot);
                                invalidate_settings_if_open();
                                ui.dirty = true;
                                changed = true;
                            }
                            UiAction::TogglePin => {
                                let snapshot = {
                                    let mut sg = ui.settings_shared.lock().unwrap();
                                    let next_pin = !sg.settings.pinned_expanded;
                                    Arc::make_mut(&mut sg.settings).pinned_expanded = next_pin;
                                    Arc::clone(&sg.settings)
                                };
                                (ui.save_settings)(&snapshot);
                                ui.dirty = true;
                                changed = true;
                            }
                            UiAction::OpenSettings => {
                                open_settings_args = Some((
                                    ui.hwnd,
                                    Arc::clone(&ui.settings_shared),
                                    SettingsCallbacks {
                                        save_settings: Box::new(|_| {}),
                                        apply_startup: Box::new(|_| {}),
                                    },
                                ));
                            }
                            UiAction::Close => {
                                should_close = true;
                            }
                        }
                    } else if is_floating {
                        let _ = KillTimer(hwnd, TIMER_HOVER_COLLAPSE);
                        let mut pt = POINT::default();
                        if GetCursorPos(&mut pt).is_ok() {
                            ui.drag_pending = true;
                            ui.drag_active = false;
                            ui.drag_start_cursor = (pt.x, pt.y);
                            ui.drag_start_center = (
                                ui.last_origin.0 + ui.last_size.0 / 2,
                                ui.last_origin.1 + ui.last_size.1 / 2,
                            );
                            begin_capture = true;
                        }
                    }
                }
            });

            if begin_capture {
                SetCapture(hwnd);
            }

            if let Some((island_hwnd, shared_st, _)) = open_settings_args {
                let cbs = SETTINGS_CALLBACKS_FACTORY.with(|f| {
                    f.borrow().as_ref().map(|make| make())
                });
                if let Some(real_cbs) = cbs {
                    open_or_focus_settings(island_hwnd, shared_st, real_cbs);
                }
            }

            if should_close {
                let _ = DestroyWindow(hwnd);
            } else if changed {
                repaint_now(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (had_capture, need_repaint) = UI_STATE.with(|c| {
                let Ok(mut borrow) = c.try_borrow_mut() else {
                    return (false, false);
                };
                let Some(ui) = borrow.as_mut() else {
                    return (false, false);
                };
                if ui.seeking_bar.take().is_some() {
                    if let Some(ms) = ui.seek_preview_ms.take() {
                        {
                            let mut guard = ui.shared.lock().unwrap();
                            guard.anchor_ms = ms;
                            guard.anchor_instant = Instant::now();
                            guard.dirty = true;
                        }
                        let _ = ui.control_tx.send(Some(MediaAction::Seek(ms)));
                    }
                    ui.dirty = true;
                    return (true, true);
                }
                if !ui.drag_pending && !ui.drag_active {
                    return (false, false);
                }
                let was_active = ui.drag_active;
                ui.drag_pending = false;
                ui.drag_active = false;

                if was_active {
                    let snapshot = Arc::clone(&ui.settings_shared.lock().unwrap().settings);
                    (ui.save_settings)(&snapshot);
                    (true, false)
                } else {
                    let pinned = ui.settings_shared.lock().unwrap().settings.pinned_expanded;
                    if !pinned && !ui.is_hovered {
                        ui.is_hovered = true;
                        ui.dirty = true;
                        (true, true)
                    } else {
                        (true, false)
                    }
                }
            });
            if had_capture {
                let _ = ReleaseCapture();
            }
            if need_repaint {
                repaint_now(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let mut need_repaint = false;
            UI_STATE.with(|c| {
                let Ok(mut b) = c.try_borrow_mut() else {
                    return;
                };
                if let Some(ui) = b.as_mut() {
                    if ui.seeking_bar.take().is_some() {
                        if let Some(ms) = ui.seek_preview_ms.take() {
                            {
                                let mut guard = ui.shared.lock().unwrap();
                                guard.anchor_ms = ms;
                                guard.anchor_instant = Instant::now();
                                guard.dirty = true;
                            }
                            let _ = ui.control_tx.send(Some(MediaAction::Seek(ms)));
                        }
                        ui.dirty = true;
                        need_repaint = true;
                    }
                    if ui.drag_active {
                        let snapshot = Arc::clone(&ui.settings_shared.lock().unwrap().settings);
                        (ui.save_settings)(&snapshot);
                    }
                    ui.drag_pending = false;
                    ui.drag_active = false;
                }
            });
            if need_repaint {
                repaint_now(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = UnregisterHotKey(hwnd, HOTKEY_CLICK_THROUGH);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

thread_local! {
    static SETTINGS_CALLBACKS_FACTORY: RefCell<Option<Box<dyn Fn() -> SettingsCallbacks>>> =
        const { RefCell::new(None) };
}

pub fn run_native_island<M, L, R, S, U>(
    services: Arc<AppServices<M, L, R, S, U>>,
) -> windows::core::Result<()>
where
    M: MediaSessionPort,
    L: LyricsProviderPort,
    R: RomanizerPort,
    S: SettingsPort,
    U: StartupPort,
{
    enable_per_monitor_dpi();

    let initial_settings = services.load_settings();
    if initial_settings.startup_mode.runs_at_login() {
        let _ = services.apply_startup(initial_settings.startup_mode);
    }
    let shared = Arc::new(Mutex::new(SharedBackendState {
        media_source: initial_settings.media_source,
        lyrics_choices: initial_settings.lyrics_choices.clone(),
        ..Default::default()
    }));
    let settings_shared = Arc::new(Mutex::new(SettingsSharedState {
        settings: Arc::new(initial_settings.clone()),
        click_through: initial_settings.click_through,
        current_track_key: String::new(),
        current_track_title: String::new(),
        current_lyrics_source: None,
        lyrics_sources: Vec::new(),
    }));

    let (lyrics_tx, lyrics_rx) = mpsc::channel::<LyricsRequest>();
    let (control_tx, control_rx) = mpsc::channel::<Option<MediaAction>>();

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let renderer = IslandRenderer::new()?;

        let hinst = GetModuleHandleW(None)?;
        let class_name = wide("AuriNativeIslandClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hIcon: windows::Win32::UI::WindowsAndMessaging::LoadIconW(hinst, PCWSTR(1 as *const u16))
                .unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let title = wide("Auri");
        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            6,
            112,
            34,
            None,
            None,
            hinst,
            None,
        )?;

        let _ = RegisterHotKey(hwnd, HOTKEY_CLICK_THROUGH, MOD_CONTROL | MOD_ALT, 'L' as u32);

        // Wake both Worker 1 (to pull new bridge lyrics immediately) and the UI thread
        // (to read the live bridge clock immediately) whenever Spotify posts an update.
        {
            let hwnd_raw = hwnd.0 as isize;
            let wake_worker_tx = control_tx.clone();
            services.set_bridge_wake(Box::new(move || {
                let _ = wake_worker_tx.send(None);
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut std::ffi::c_void),
                    WM_APP_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }));
        }

        // Worker 1: SMTC Poller + media transport executor
        {
            let svc = Arc::clone(&services);
            let st = Arc::clone(&shared);
            let hwnd_raw = hwnd.0 as isize;
            std::thread::spawn(move || {
                let mut last_track_key = String::new();
                let mut last_choice = None;
                loop {
                    let source = st.lock().unwrap().media_source;
                    while let Ok(ev) = control_rx.try_recv() {
                        if let Some(action) = ev {
                            let _ = svc.control_media(action, source);
                        }
                    }

                    if let Ok(media_opt) = svc.poll_media(source) {
                        // Stamped now: the position belongs to this moment, not after lyric work.
                        let now = Instant::now();
                        // Built before locking: romanizing must not stall the UI thread.
                        let choice = media_opt.as_ref().and_then(|m| {
                            st.lock().unwrap().lyrics_choices.get(&m.track_key()).copied()
                        });
                        let bridge_clock_active = media_opt
                            .as_ref()
                            .is_some_and(|m| svc.has_fresh_bridge_clock(m));
                        let bridge = media_opt
                            .as_ref()
                            .and_then(|m| svc.bridge_lyrics(m, choice));
                        let synced_online = media_opt
                            .as_ref()
                            .and_then(|m| svc.sync_cached_with_bridge(m, choice));
                        let sources = media_opt
                            .as_ref()
                            .map(|m| svc.lyrics_sources(m))
                            .unwrap_or_default();
                        let mut wake = false;
                        {
                            let mut guard = st.lock().unwrap();
                            if guard.lyrics_sources != sources {
                                guard.lyrics_sources = sources;
                                guard.dirty = true;
                                wake = true;
                            }
                            if let Some(aligned) = synced_online {
                                guard.lyrics = aligned;
                                guard.dirty = true;
                                wake = true;
                            }
                            if guard.bridge_lyrics.as_ref().map(Arc::as_ptr)
                                != bridge.as_ref().map(Arc::as_ptr)
                            {
                                guard.bridge_lyrics = bridge;
                                guard.dirty = true;
                                wake = true;
                            }
                            match media_opt {
                                None => {
                                    if guard.media.is_some() {
                                        wake = true;
                                    }
                                    guard.media = None;
                                    guard.track_key.clear();
                                    guard.anchor_ms = 0;
                                    guard.lyrics = Arc::new(TrackLyrics::default());
                                    guard.loading_lyrics = false;
                                    guard.retry_after = None;
                                    last_track_key.clear();
                                    guard.dirty = true;
                                }
                                Some(mut m) => {
                                    let key = m.track_key();
                                    // Never drop already-loaded album art on a transient None poll for the same track.
                                    if m.album_art.is_none() && guard.track_key == key {
                                        if let Some(prev_art) =
                                            guard.media.as_ref().and_then(|pm| pm.album_art.as_ref())
                                        {
                                            m.album_art = Some(Arc::clone(prev_art));
                                        }
                                    }
                                    let m_arc = Arc::new(m);
                                    let was_none = guard.media.is_none();
                                    let estimated = if guard
                                        .media
                                        .as_ref()
                                        .map(|pm| pm.is_playing)
                                        .unwrap_or(false)
                                    {
                                        guard.anchor_ms
                                            + guard.anchor_instant.elapsed().as_millis() as i64
                                    } else {
                                        guard.anchor_ms
                                    };
                                    let drift = (m_arc.position_ms - estimated).abs();
                                    let playing_changed = guard
                                        .media
                                        .as_ref()
                                        .map(|pm| pm.is_playing != m_arc.is_playing)
                                        .unwrap_or(true);

                                    let snap_ms = if bridge_clock_active { 150 } else { 700 };
                                    let deadband_ms = if bridge_clock_active { 15 } else { 60 };
                                    let gain_div = if bridge_clock_active { 2 } else { 4 };

                                    if guard.track_key != key || playing_changed || drift > snap_ms {
                                        guard.anchor_ms = m_arc.position_ms;
                                        guard.anchor_instant = now;
                                        guard.dirty = true;
                                    } else if drift > deadband_ms && m_arc.is_playing {
                                        // Converge clock drift smoothly without jumping
                                        let delta = m_arc.position_ms - estimated;
                                        guard.anchor_ms = estimated + delta / gain_div;
                                        guard.anchor_instant = now;
                                    }

                                    let should_retry = !guard.loading_lyrics
                                        && guard.retry_after.is_some_and(|t| now >= t);

                                    if last_track_key != key || should_retry {
                                        last_track_key = key.clone();
                                        guard.track_key = key;
                                        if should_retry {
                                            guard.retry_after = None;
                                        } else {
                                            guard.lyrics = Arc::new(TrackLyrics::default());
                                        }
                                        guard.loading_lyrics = true;
                                        guard.dirty = true;
                                        wake = true;
                                        last_choice = choice;
                                        guard.lyrics_request += 1;
                                        let _ = lyrics_tx.send(LyricsRequest {
                                            id: guard.lyrics_request,
                                            media: Arc::clone(&m_arc),
                                            choice,
                                            song_start: true,
                                        });
                                        // If SMTC had no cover art on track start, fetch asynchronously
                                        // (Spotify CDN / iTunes Search) without stalling media polling.
                                        if m_arc.album_art.is_none() {
                                            let svc_art = Arc::clone(&svc);
                                            let st_art = Arc::clone(&st);
                                            let m_art = Arc::clone(&m_arc);
                                            let key_art = last_track_key.clone();
                                            std::thread::spawn(move || {
                                                if let Some(art) =
                                                    svc_art.fetch_fallback_album_art(&m_art)
                                                {
                                                    let mut updated = false;
                                                    {
                                                        let mut g = st_art.lock().unwrap();
                                                        if g.track_key == key_art {
                                                            if let Some(cur) = g.media.as_mut() {
                                                                if cur.album_art.is_none() {
                                                                    Arc::make_mut(cur).album_art =
                                                                        Some(art);
                                                                    g.dirty = true;
                                                                    updated = true;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    if updated {
                                                        let _ = PostMessageW(
                                                            HWND(hwnd_raw as *mut std::ffi::c_void),
                                                            WM_APP_WAKE,
                                                            WPARAM(0),
                                                            LPARAM(0),
                                                        );
                                                    }
                                                }
                                            });
                                        }
                                    } else if last_choice != choice {
                                        // Already fetched: swap without a loading state.
                                        last_choice = choice;
                                        guard.lyrics_request += 1;
                                        let _ = lyrics_tx.send(LyricsRequest {
                                            id: guard.lyrics_request,
                                            media: Arc::clone(&m_arc),
                                            choice,
                                            song_start: false,
                                        });
                                    } else if was_none || playing_changed {
                                        wake = true;
                                    }
                                    let art_changed = guard
                                        .media
                                        .as_ref()
                                        .and_then(|pm| pm.album_art.as_ref().map(Arc::as_ptr))
                                        != m_arc.album_art.as_ref().map(Arc::as_ptr);
                                    if art_changed {
                                        guard.dirty = true;
                                        wake = true;
                                    }
                                    guard.media = Some(m_arc);
                                }
                            }
                        }
                        if wake {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut std::ffi::c_void),
                                WM_APP_WAKE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }

                    let poll_ms = {
                        let g = st.lock().unwrap();
                        if g.media.is_none() {
                            1200
                        } else if g
                            .media
                            .as_deref()
                            .is_some_and(|m| m.is_playing && svc.has_fresh_bridge_clock(m))
                        {
                            150
                        } else {
                            400
                        }
                    };
                    if let Ok(first) = control_rx.recv_timeout(Duration::from_millis(poll_ms)) {
                        let source = st.lock().unwrap().media_source;
                        if let Some(action) = first {
                            let _ = svc.control_media(action, source);
                        }
                        while let Ok(ev) = control_rx.try_recv() {
                            if let Some(action) = ev {
                                let _ = svc.control_media(action, source);
                            }
                        }
                    }
                }
            });
        }

        // Warmup romanizer & AMLL index on a separate thread so Worker 2 serves song #1 immediately.
        {
            let svc = Arc::clone(&services);
            std::thread::spawn(move || {
                svc.warmup_romanizer();
            });
        }

        // Worker 2: Background lyrics fetcher & romanizer
        {
            let svc = Arc::clone(&services);
            let st = Arc::clone(&shared);
            let hwnd_raw = hwnd.0 as isize;
            std::thread::spawn(move || {
                while let Ok(first) = lyrics_rx.recv() {
                    let req = newest_request(first, &lyrics_rx);
                    let req_key = req.media.track_key();
                    let outcome = svc.load_track_lyrics(&req.media, req.choice, req.song_start);
                    let sources = svc.lyrics_sources(&req.media);
                    let mut updated = false;
                    {
                        let mut guard = st.lock().unwrap();
                        if guard.lyrics_request == req.id && guard.track_key == req_key {
                            guard.loading_lyrics = false;
                            guard.lyrics_sources = sources;
                            guard.dirty = true;
                            updated = true;
                            match outcome {
                                Ok(loaded) => {
                                    guard.lyrics = loaded;
                                    guard.retry_after = None;
                                }
                                Err(_) => {
                                    guard.retry_after =
                                        Some(Instant::now() + Duration::from_secs(10));
                                }
                            }
                        }
                    }
                    if updated {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut std::ffi::c_void),
                            WM_APP_WAKE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        }

        let svc_save = Arc::clone(&services);
        let svc_startup = Arc::clone(&services);
        let svc_clock = Arc::clone(&services);
        let svc_factory = Arc::clone(&services);

        SETTINGS_CALLBACKS_FACTORY.with(|f| {
            *f.borrow_mut() = Some(Box::new(move || {
                let s1 = Arc::clone(&svc_factory);
                let s2 = Arc::clone(&svc_factory);
                SettingsCallbacks {
                    save_settings: Box::new(move |cfg| s1.save_settings(cfg)),
                    apply_startup: Box::new(move |en| {
                        let _ = s2.apply_startup(en);
                    }),
                }
            }));
        });

        let tray = TrayIcon::new(hwnd);

        UI_STATE.with(|c| {
            *c.borrow_mut() = Some(UiController {
                hwnd,
                _tray: tray,
                renderer,
                shared,
                settings_shared,
                control_tx,
                save_settings: Box::new(move |s| svc_save.save_settings(s)),
                _apply_startup: Box::new(move |en| {
                    let _ = svc_startup.apply_startup(en);
                }),
                live_clock: Box::new(move |m| svc_clock.live_spotify_clock(m)),
                is_hovered: false,
                tracking_mouse: false,
                hovered_action: None,
                tooltip_ready: false,
                seeking_bar: None,
                seek_preview_ms: None,
                hits: Vec::new(),
                anim_time_sec: 0.0,
                timer_ms: 250,
                morph_t: if initial_settings.pinned_expanded {
                    1.0
                } else {
                    0.0
                },
                last_active_idx: None,
                lyric_slide_px: 0.0,
                last_tick_instant: Instant::now(),
                is_visible: !initial_settings.should_hide_when_idle()
                    || initial_settings.pinned_expanded,
                taskbar_top: None,
                last_origin: (0, 6),
                last_size: (112, 34),
                drag_pending: false,
                drag_active: false,
                drag_start_cursor: (0, 0),
                drag_start_center: (0, 0),
                dirty: true,
            });
        });

        set_window_click_through(hwnd, initial_settings.click_through);

        let show_initially =
            !initial_settings.should_hide_when_idle() || initial_settings.pinned_expanded;
        if show_initially {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            enforce_topmost(hwnd);
            repaint_now(hwnd);
            let _ = SetTimer(hwnd, TIMER_FRAME, 250, None);
        } else {
            UI_STATE.with(|c| {
                if let Some(ui) = c.borrow_mut().as_mut() {
                    ui.timer_ms = 0;
                }
            });
        }
        let _ = SetTimer(hwnd, TIMER_TOPMOST, 1000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UI_STATE.with(|c| {
            *c.borrow_mut() = None;
        });
        SETTINGS_CALLBACKS_FACTORY.with(|f| {
            *f.borrow_mut() = None;
        });
    }

    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: u64, title: &str, song_start: bool) -> LyricsRequest {
        LyricsRequest {
            id,
            media: Arc::new(MediaState {
                title: title.into(),
                artist: "Artist".into(),
                album: String::new(),
                is_playing: true,
                position_ms: 0,
                duration_ms: 0,
                source_app: "Spotify.exe".into(),
                album_art: None,
            }),
            choice: None,
            song_start,
        }
    }

    #[test]
    fn worker_handles_only_the_newest_request() {
        let (tx, rx) = mpsc::channel();
        tx.send(request(2, "B", true)).unwrap();
        tx.send(request(3, "C", true)).unwrap();
        let req = newest_request(request(1, "A", true), &rx);
        assert_eq!((req.id, req.media.title.as_str()), (3, "C"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn source_change_keeps_choice_and_song_start_of_same_track() {
        let (tx, rx) = mpsc::channel();
        let mut change = request(2, "A", false);
        change.choice = Some(LyricsSource::Lrclib);
        tx.send(change).unwrap();
        let req = newest_request(request(1, "A", true), &rx);
        assert_eq!(req.choice, Some(LyricsSource::Lrclib));
        assert!(req.song_start);

        // A different track's start does not leak into the next track's source change.
        tx.send(request(4, "B", false)).unwrap();
        assert!(!newest_request(request(3, "A", true), &rx).song_start);
    }

    #[test]
    fn keeps_fast_frame_timer_while_playing_even_without_lyrics() {
        assert_eq!(frame_timer_ms(false, false, true), 15);
        assert_eq!(frame_timer_ms(true, false, false), 15);
        assert_eq!(frame_timer_ms(false, true, false), 15);
        assert_eq!(frame_timer_ms(false, false, false), 250);
    }
}