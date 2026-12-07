use crate::application::AppServices;
use crate::domain::lrc::find_active_line_index;
use crate::domain::{
    AppSettings, ExpandTrigger, LyricsProviderPort, LyricsSource, MediaAction, MediaSessionPort, MediaSource,
    MediaState, PillStyle, RomajiMode, RomanizerPort, SettingsPort, StartupPort, TrackLyrics,
};
use crate::presentation::monitors::{
    enable_per_monitor_dpi, get_monitor, overlaying_taskbar_top, resolve_island_origin,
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
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, UnregisterHotKey, MOD_ALT, MOD_CONTROL, TME_LEAVE,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowLongW,
    KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetTimer,
    SetWindowLongW, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GWL_EXSTYLE, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APP_WAKE: u32 = 0x8001;
const HOTKEY_CLICK_THROUGH: i32 = 1;

const TIMER_FRAME: usize = 1;
const TIMER_TOPMOST: usize = 2;
const TIMER_HOVER_EXPAND: usize = 3;
const TIMER_HOVER_COLLAPSE: usize = 4;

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
    tray: TrayIcon,
    renderer: IslandRenderer,
    shared: Arc<Mutex<SharedBackendState>>,
    settings_shared: Arc<Mutex<SettingsSharedState>>,
    control_tx: mpsc::Sender<MediaAction>,
    save_settings: Box<dyn Fn(&AppSettings)>,
    _apply_startup: Box<dyn Fn(bool)>,
    is_hovered: bool,
    tracking_mouse: bool,
    hovered_action: Option<UiAction>,
    hits: Vec<HitRegion>,
    start_time: Instant,
    timer_ms: u32,
    morph_t: f32,
    last_active_idx: Option<usize>,
    lyric_slide_px: f32,
    last_tick_instant: Instant,
    is_visible: bool,
    taskbar_top: Option<i32>,
    dirty: bool,
}

thread_local! {
    static UI_STATE: RefCell<Option<UiController>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

fn repaint_now(hwnd: HWND) {
    UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ui) = borrow.as_mut() else {
            return;
        };

        let (media, lyrics, loading_lyrics, display_ms, is_playing, backend_dirty, sources) = {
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
                guard.lyrics_sources.clone(),
            )
        };

        let (settings, source_changed) = {
            let mut sg = ui.settings_shared.lock().unwrap();
            sg.current_track_key = media.as_ref().map(|m| m.track_key()).unwrap_or_default();
            sg.current_track_title = media.as_ref().map(|m| m.title.clone()).unwrap_or_default();
            let changed =
                sg.current_lyrics_source != lyrics.source || sg.lyrics_sources != sources;
            sg.current_lyrics_source = lyrics.source;
            sg.lyrics_sources = sources;
            (sg.settings.clone(), changed)
        };
        if source_changed {
            invalidate_settings_if_open();
        }

        let is_idle = media.is_none();
        let is_expanded = settings.pinned_expanded || ui.is_hovered;
        let should_hide = settings.hide_when_idle && is_idle && !is_expanded;

        if should_hide {
            if ui.is_visible {
                ui.is_visible = false;
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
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

        let is_sliding = ui.lyric_slide_px.abs() > 0.25;
        if is_sliding {
            ui.lyric_slide_px *= (-dt * 9.5).exp();
            if ui.lyric_slide_px.abs() <= 0.25 {
                ui.lyric_slide_px = 0.0;
            }
        }

        // Adaptive timer: 15ms (~64Hz Windows tick) while something moves smoothly (morph, slide,
        // lyric sweep), 250ms otherwise; that still ticks the progress bar when no lyrics exist.
        let is_sweeping = is_playing && !lyrics.lines.is_empty();
        let is_animating = is_morphing || is_sliding || is_sweeping;
        let want_timer = if is_animating { 15 } else { 250 };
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

        let (mut mon, _) = get_monitor(settings.monitor_index);
        if let Some(top) = ui.taskbar_top.filter(|_| at_bottom) {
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
                PillStyle::MinimalArt => 40.0,
            }
        };
        let closed_r = closed_h * 0.5;

        // Expanded Nusa Screenshot 1 dimensions: 580x192 body + 16px ears = 612x195
        let exp_w = 612.0f32;
        let exp_h = 195.0f32;
        let exp_r = 26.0f32;

        let cur_w = closed_w + (exp_w - closed_w) * ui.morph_t;
        let cur_h = closed_h + (exp_h - closed_h) * ui.morph_t;
        let cur_r = closed_r + (exp_r - closed_r) * ui.morph_t;

        let cur_w_px = (cur_w * scale).round() as i32;
        let cur_h_px = (cur_h * scale).round() as i32;
        let y_gap_px = ((6.0 * (1.0 - ui.morph_t)) * mon.dpi_scale).round() as i32;
        let (dst_x, dst_y) =
            resolve_island_origin(&mon, settings.island_position, cur_w_px, cur_h_px, y_gap_px);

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
            anim_time_sec: ui.start_time.elapsed().as_secs_f32(),
        };

        ui.hits = ui.renderer.render_to_window(hwnd, &snap);
    });
}

fn open_settings_window_now() {
    let args = UI_STATE.with(|c| {
        c.borrow()
            .as_ref()
            .map(|ui| (ui.hwnd, Arc::clone(&ui.settings_shared)))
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
                UI_STATE.with(|c| {
                    if let Some(ui) = c.borrow().as_ref() {
                        let ct = ui.settings_shared.lock().unwrap().click_through;
                        ui.tray.show_context_menu(ct);
                    }
                });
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
            UI_STATE.with(|c| {
                if let Some(ui) = c.borrow_mut().as_mut() {
                    ui.dirty = true;
                }
            });
            repaint_now(hwnd);
            LRESULT(0)
        }
        WM_APP_WAKE => {
            UI_STATE.with(|c| {
                if let Some(ui) = c.borrow_mut().as_mut() {
                    ui.dirty = true;
                }
            });
            repaint_now(hwnd);
            LRESULT(0)
        }
        WM_APP_SETTINGS_CHANGED => {
            UI_STATE.with(|c| {
                if let Some(ui) = c.borrow_mut().as_mut() {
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
            });
            repaint_now(hwnd);
            LRESULT(0)
        }
        WM_APP_TOGGLE_CLICK_THROUGH | WM_HOTKEY => {
            if msg == WM_APP_TOGGLE_CLICK_THROUGH || wparam.0 as i32 == HOTKEY_CLICK_THROUGH {
                let next_ct = UI_STATE.with(|c| {
                    let mut b = c.borrow_mut();
                    let Some(ui) = b.as_mut() else {
                        return false;
                    };
                    let (next, saved_copy) = {
                        let mut sg = ui.settings_shared.lock().unwrap();
                        sg.settings.click_through = !sg.settings.click_through;
                        sg.click_through = sg.settings.click_through;
                        (sg.click_through, sg.settings.clone())
                    };
                    (ui.save_settings)(&saved_copy);
                    if next {
                        ui.is_hovered = false;
                        ui.hovered_action = None;
                        ui.dirty = true;
                    }
                    next
                });
                set_window_click_through(hwnd, next_ct);
                invalidate_settings_if_open();
                repaint_now(hwnd);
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
                        if let Some(ui) = c.borrow_mut().as_mut() {
                            ui.is_hovered = true;
                            ui.dirty = true;
                        }
                    });
                    repaint_now(hwnd);
                }
                TIMER_HOVER_COLLAPSE => {
                    let _ = KillTimer(hwnd, TIMER_HOVER_COLLAPSE);
                    UI_STATE.with(|c| {
                        if let Some(ui) = c.borrow_mut().as_mut() {
                            ui.is_hovered = false;
                            ui.hovered_action = None;
                            ui.dirty = true;
                        }
                    });
                    repaint_now(hwnd);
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
                if let Some(ui) = c.borrow_mut().as_mut() {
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
                if let Some(ui) = c.borrow_mut().as_mut() {
                    ui.tracking_mouse = false;
                    ui.hovered_action = None;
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

            UI_STATE.with(|c| {
                if let Some(ui) = c.borrow_mut().as_mut() {
                    let pinned = ui.settings_shared.lock().unwrap().settings.pinned_expanded;
                    let is_expanded = pinned || ui.is_hovered;
                    if !is_expanded {
                        let _ = KillTimer(hwnd, TIMER_HOVER_EXPAND);
                        ui.is_hovered = true;
                        ui.dirty = true;
                        changed = true;
                        return;
                    }

                    if let Some(hit) = ui.hits.iter().find(|h| h.contains(x, y)) {
                        match hit.action {
                            UiAction::Prev => {
                                let _ = ui.control_tx.send(MediaAction::Prev);
                            }
                            UiAction::TogglePlay => {
                                let _ = ui.control_tx.send(MediaAction::Toggle);
                            }
                            UiAction::Next => {
                                let _ = ui.control_tx.send(MediaAction::Next);
                            }
                            UiAction::CycleRomaji => {
                                let snapshot = {
                                    let mut sg = ui.settings_shared.lock().unwrap();
                                    sg.settings.romaji_mode = sg.settings.romaji_mode.cycle();
                                    sg.settings.clone()
                                };
                                (ui.save_settings)(&snapshot);
                                invalidate_settings_if_open();
                                ui.dirty = true;
                                changed = true;
                            }
                            UiAction::TogglePin => {
                                let snapshot = {
                                    let mut sg = ui.settings_shared.lock().unwrap();
                                    sg.settings.pinned_expanded = !sg.settings.pinned_expanded;
                                    sg.settings.clone()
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
                    }
                }
            });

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
    let shared = Arc::new(Mutex::new(SharedBackendState {
        media_source: initial_settings.media_source,
        lyrics_choices: initial_settings.lyrics_choices.clone(),
        ..Default::default()
    }));
    let settings_shared = Arc::new(Mutex::new(SettingsSharedState {
        settings: initial_settings.clone(),
        click_through: initial_settings.click_through,
        current_track_key: String::new(),
        current_track_title: String::new(),
        current_lyrics_source: None,
        lyrics_sources: Vec::new(),
    }));

    let (lyrics_tx, lyrics_rx) = mpsc::channel::<LyricsRequest>();
    let (control_tx, control_rx) = mpsc::channel::<MediaAction>();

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

        // Worker 1: SMTC Poller (400ms) + media transport executor
        {
            let svc = Arc::clone(&services);
            let st = Arc::clone(&shared);
            let hwnd_raw = hwnd.0 as isize;
            std::thread::spawn(move || {
                let mut last_track_key = String::new();
                let mut last_choice = None;
                loop {
                    let source = st.lock().unwrap().media_source;
                    while let Ok(action) = control_rx.try_recv() {
                        let _ = svc.control_media(action, source);
                    }

                    if let Ok(media_opt) = svc.poll_media(source) {
                        // Stamped now: the position belongs to this moment, not after lyric work.
                        let now = Instant::now();
                        // Built before locking: romanizing must not stall the UI thread.
                        let choice = media_opt.as_ref().and_then(|m| {
                            st.lock().unwrap().lyrics_choices.get(&m.track_key()).copied()
                        });
                        let bridge = media_opt
                            .as_ref()
                            .and_then(|m| svc.bridge_lyrics(m, choice));
                        let sources = media_opt
                            .as_ref()
                            .map(|m| svc.lyrics_sources(m))
                            .unwrap_or_default();
                        let mut wake = false;
                        {
                            let mut guard = st.lock().unwrap();
                            if guard.lyrics_sources != sources {
                                guard.lyrics_sources = sources;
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
                                Some(m) => {
                                    let m_arc = Arc::new(m);
                                    let key = m_arc.track_key();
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

                                    if guard.track_key != key || playing_changed || drift > 700 {
                                        guard.anchor_ms = m_arc.position_ms;
                                        guard.anchor_instant = now;
                                        guard.dirty = true;
                                    } else if drift > 60 && m_arc.is_playing {
                                        // Smoothly converge small SMTC clock drift without jumping
                                        let delta = m_arc.position_ms - estimated;
                                        guard.anchor_ms = estimated + delta / 4;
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

                    std::thread::sleep(Duration::from_millis(400));
                }
            });
        }

        // Worker 2: Background lyrics fetcher & romanizer (warms kakasi dictionary at startup)
        {
            let svc = Arc::clone(&services);
            let st = Arc::clone(&shared);
            let hwnd_raw = hwnd.0 as isize;
            std::thread::spawn(move || {
                svc.warmup_romanizer();
                while let Ok(first) = lyrics_rx.recv() {
                    let req = newest_request(first, &lyrics_rx);
                    let req_key = req.media.track_key();
                    let outcome = svc.load_track_lyrics(&req.media, req.choice, req.song_start);
                    let mut updated = false;
                    {
                        let mut guard = st.lock().unwrap();
                        if guard.lyrics_request == req.id && guard.track_key == req_key {
                            guard.loading_lyrics = false;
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
                tray,
                renderer,
                shared,
                settings_shared,
                control_tx,
                save_settings: Box::new(move |s| svc_save.save_settings(s)),
                _apply_startup: Box::new(move |en| {
                    let _ = svc_startup.apply_startup(en);
                }),
                is_hovered: false,
                tracking_mouse: false,
                hovered_action: None,
                hits: Vec::new(),
                start_time: Instant::now(),
                timer_ms: 250,
                morph_t: if initial_settings.pinned_expanded {
                    1.0
                } else {
                    0.0
                },
                last_active_idx: None,
                lyric_slide_px: 0.0,
                last_tick_instant: Instant::now(),
                is_visible: !initial_settings.hide_when_idle,
                taskbar_top: None,
                dirty: true,
            });
        });

        set_window_click_through(hwnd, initial_settings.click_through);

        if !initial_settings.hide_when_idle || initial_settings.pinned_expanded {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            enforce_topmost(hwnd);
            repaint_now(hwnd);
        }

        let _ = SetTimer(hwnd, TIMER_FRAME, 250, None);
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
}