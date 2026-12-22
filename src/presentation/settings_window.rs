use crate::domain::{
    AccentMode, AppSettings, BgEffect, ExpandTrigger, HorizontalAlign, KaraokeEffect,
    LyricsSource, MediaSource, PillStyle, PlayerLayout, RomajiMode, StartupMode, ACCENT_PRESETS,
    FONT_MAX_PX, FONT_MIN_PX, OFFSET_STEP_MS, OPACITY_MAX_PCT, OPACITY_MIN_PCT, OPACITY_STEP_PCT,
    SCALE_MAX_PCT, SCALE_MIN_PCT, SCALE_STEP_PCT,
};
use crate::presentation::monitors::get_monitor;
use crate::presentation::renderer::{make_text_format, rgba};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowRect, IsZoomed,
    KillTimer, LoadCursorW, PostMessageW, RegisterClassW, SetTimer, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOPMOST, IDC_ARROW, MINMAXINFO, SWP_FRAMECHANGED,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MAXIMIZE, SW_RESTORE, SW_SHOW,
    WM_CAPTURECHANGED, WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCMOUSEMOVE,
    WM_NCPAINT, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_TOPMOST, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_THICKFRAME,
};

pub const WM_APP_SETTINGS_CHANGED: u32 = 0x8002;
pub const WM_APP_TOGGLE_CLICK_THROUGH: u32 = 0x8003;
const TIMER_SETTINGS_TOOLTIP: usize = 1;
const TOOLTIP_DELAY_MS: u32 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Behavior,
    Appearance,
    Lyrics,
    Source,
}

impl SettingsTab {
    const ALL: [Self; 4] = [Self::Behavior, Self::Appearance, Self::Lyrics, Self::Source];

    fn label(self) -> &'static str {
        match self {
            Self::Behavior => "Behavior",
            Self::Appearance => "Appearance",
            Self::Lyrics => "Lyrics",
            Self::Source => "Source",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropdownId {
    StartupMode,
    ExpandTrigger,
    Position,
    BgEffect,
    PlayerLayout,
    PillStyle,
    RomajiMode,
    KaraokeEffect,
    LyricsSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    Scale,
    Opacity,
    FontSize,
}

#[derive(Debug, Clone, Copy)]
struct SliderHit {
    kind: SliderKind,
    track_left: f32,
    track_right: f32,
    top: f32,
    bottom: f32,
    min: u32,
    max: u32,
}

impl SliderHit {
    fn contains(&self, x: f32, y: f32, pad: f32) -> bool {
        x >= self.track_left - pad
            && x <= self.track_right + pad
            && y >= self.top
            && y <= self.bottom
    }
}

fn slider_value_from_x(x: f32, track_left: f32, track_right: f32, min: u32, max: u32) -> u32 {
    let span = (track_right - track_left).max(1.0);
    let t = ((x - track_left) / span).clamp(0.0, 1.0);
    let val = min as f32 + t * (max - min) as f32;
    (val.round() as u32).clamp(min, max)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsAction {
    ToggleMaximize,
    Close,
    QuitApp,
    SelectTab(SettingsTab),
    ToggleDropdown(DropdownId),
    SetStartupMode(StartupMode),
    SetExpandTrigger(ExpandTrigger),
    ToggleHideIdle,
    ToggleClickThrough,
    PrevMonitor,
    NextMonitor,
    SetPosition(HorizontalAlign),
    ScaleMinus,
    ScalePlus,
    OpacityMinus,
    OpacityPlus,
    ToggleAlbumAccent,
    SelectFixedAccent(usize),
    SetBgEffect(BgEffect),
    SetPlayerLayout(PlayerLayout),
    SetPillStyle(PillStyle),
    SetRomaji(RomajiMode),
    SetKaraokeEffect(KaraokeEffect),
    FontMinus,
    FontPlus,
    GlobalOffsetMinus,
    GlobalOffsetPlus,
    GlobalOffsetReset,
    SongOffsetMinus,
    SongOffsetPlus,
    SongOffsetReset,
    SetLyricsSource(Option<LyricsSource>),
    SetSourceSpotify,
    SetSourceAny,
    InfoTip(&'static str),
}

#[derive(Debug, Clone, Copy)]
struct SettingsHit {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    action: SettingsAction,
}

impl SettingsHit {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

pub struct SettingsSharedState {
    pub settings: Arc<AppSettings>,
    pub click_through: bool,
    pub current_track_key: String,
    pub current_track_title: String,
    /// Source of the lyrics on screen, and all that have lyrics for this song.
    pub current_lyrics_source: Option<LyricsSource>,
    pub lyrics_sources: Vec<LyricsSource>,
}

pub struct SettingsCallbacks {
    pub save_settings: Box<dyn Fn(&AppSettings)>,
    pub apply_startup: Box<dyn Fn(StartupMode)>,
}

struct SettingsWinController {
    hwnd: HWND,
    island_hwnd: HWND,
    shared: Arc<Mutex<SettingsSharedState>>,
    callbacks: SettingsCallbacks,
    tab: SettingsTab,
    open_dropdown: Option<DropdownId>,
    hovered: Option<SettingsAction>,
    tooltip_ready: bool,
    hovered_slider: Option<SliderKind>,
    dragging_slider: Option<SliderHit>,
    hits: Vec<SettingsHit>,
    sliders: Vec<SliderHit>,
    scale: f32,
    _d2d: ID2D1Factory,
    dw: IDWriteFactory,
    dc_rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    fmt_title: IDWriteTextFormat,
    fmt_nav: IDWriteTextFormat,
    fmt_label: IDWriteTextFormat,
    fmt_val: IDWriteTextFormat,
    fmt_tooltip: IDWriteTextFormat,
    fmt_hint: IDWriteTextFormat,
}

thread_local! {
    static SETTINGS_WIN: RefCell<Option<SettingsWinController>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn open_or_focus_settings(
    island_hwnd: HWND,
    shared: Arc<Mutex<SettingsSharedState>>,
    callbacks: SettingsCallbacks,
) {
    let existing = SETTINGS_WIN.with(|c| c.borrow().as_ref().map(|w| w.hwnd));
    if let Some(hwnd) = existing {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(hwnd, None, false);
        }
        return;
    }

    let mon_idx = shared.lock().map(|g| g.settings.monitor_index).unwrap_or(0);
    let (mon, _) = get_monitor(mon_idx);
    let s = mon.dpi_scale;
    let w_px = (540.0 * s).round() as i32;
    let h_px = (480.0 * s).round() as i32;
    let x = mon.left + (mon.width - w_px) / 2;
    let y = mon.top + (mon.height - h_px) / 2;

    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            return;
        };
        let class_name = wide("AuriSettingsClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinst.into(),
            hIcon: windows::Win32::UI::WindowsAndMessaging::LoadIconW(hinst, PCWSTR(1 as *const u16))
                .unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let Ok(d2d): windows::core::Result<ID2D1Factory> =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
        else {
            return;
        };
        let Ok(dw): windows::core::Result<IDWriteFactory> =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
        else {
            return;
        };
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
            ..Default::default()
        };
        let Ok(dc_rt) = d2d.CreateDCRenderTarget(&rt_props) else {
            return;
        };
        let Ok(brush) = dc_rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) else {
            return;
        };

        let Ok(fmt_title) = make_text_format(
            &dw,
            13.5 * s,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) else {
            return;
        };
        let Ok(fmt_nav) = make_text_format(
            &dw,
            12.5 * s,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) else {
            return;
        };
        let Ok(fmt_label) = make_text_format(
            &dw,
            12.5 * s,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) else {
            return;
        };
        let Ok(fmt_val) = make_text_format(
            &dw,
            11.5 * s,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) else {
            return;
        };
        let Ok(fmt_tooltip) = make_text_format(
            &dw,
            9.5 * s,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) else {
            return;
        };
        let Ok(fmt_hint) = make_text_format(
            &dw,
            10.5 * s,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            true,
        ) else {
            return;
        };

        let title = wide("Auri Settings");
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX,
            x,
            y,
            w_px,
            h_px,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        SETTINGS_WIN.with(|c| {
            *c.borrow_mut() = Some(SettingsWinController {
                hwnd,
                island_hwnd,
                shared,
                callbacks,
                tab: SettingsTab::Behavior,
                open_dropdown: None,
                hovered: None,
                tooltip_ready: false,
                hovered_slider: None,
                dragging_slider: None,
                hits: Vec::new(),
                sliders: Vec::new(),
                scale: s,
                _d2d: d2d,
                dw,
                dc_rt,
                brush,
                fmt_title,
                fmt_nav,
                fmt_label,
                fmt_val,
                fmt_tooltip,
                fmt_hint,
            });
        });

        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

pub fn invalidate_settings_if_open() {
    SETTINGS_WIN.with(|c| {
        if let Some(w) = c.borrow().as_ref() {
            unsafe {
                let _ = InvalidateRect(w.hwnd, None, false);
            }
        }
    });
}

impl SettingsWinController {
    #[inline]
    fn set_brush(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe {
            self.brush.SetColor(&c);
        }
        &self.brush
    }

    fn draw_text(&self, text: &str, fmt: &IDWriteTextFormat, rect: D2D_RECT_F, col: D2D1_COLOR_F) {
        if text.is_empty() {
            return;
        }
        unsafe {
            let wt: Vec<u16> = text.encode_utf16().collect();
            self.dc_rt.DrawText(
                &wt,
                fmt,
                &rect,
                self.set_brush(col),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn draw_pill_btn(
        &mut self,
        rect: D2D_RECT_F,
        label: &str,
        action: SettingsAction,
        active: bool,
        accent: D2D1_COLOR_F,
    ) {
        let hov = self.hovered == Some(action);
        let bg = if (action == SettingsAction::Close || action == SettingsAction::QuitApp) && hov {
            rgba(0.90, 0.25, 0.25, 0.90)
        } else if hov {
            rgba(1.0, 1.0, 1.0, 0.16)
        } else if active {
            rgba(accent.r, accent.g, accent.b, 0.24)
        } else {
            rgba(1.0, 1.0, 1.0, 0.08)
        };
        let fg = if active && !hov {
            accent
        } else {
            rgba(1.0, 1.0, 1.0, 0.94)
        };
        let r = 8.0 * self.scale;
        unsafe {
            self.dc_rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: r,
                    radiusY: r,
                },
                self.set_brush(bg),
            );
        }
        self.draw_text(label, &self.fmt_val, rect, fg);
        self.hits.push(SettingsHit {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            action,
        });
    }

    fn draw_dropdown_btn(
        &mut self,
        rect: D2D_RECT_F,
        label: &str,
        id: DropdownId,
        accent: D2D1_COLOR_F,
        open_anchor: &mut Option<(DropdownId, D2D_RECT_F)>,
    ) {
        let s = self.scale;
        let act = SettingsAction::ToggleDropdown(id);
        let is_open = self.open_dropdown == Some(id);
        let hov = self.hovered == Some(act);
        let bg = if is_open {
            rgba(accent.r, accent.g, accent.b, 0.24)
        } else if hov {
            rgba(1.0, 1.0, 1.0, 0.15)
        } else {
            rgba(1.0, 1.0, 1.0, 0.09)
        };
        let border = if is_open {
            rgba(accent.r, accent.g, accent.b, 0.85)
        } else if hov {
            rgba(1.0, 1.0, 1.0, 0.28)
        } else {
            rgba(1.0, 1.0, 1.0, 0.16)
        };
        let r = 8.0 * s;
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.dc_rt.FillRoundedRectangle(&rr, self.set_brush(bg));
            self.dc_rt
                .DrawRoundedRectangle(&rr, self.set_brush(border), 1.0, None);
        }
        self.draw_text(
            label,
            &self.fmt_label,
            D2D_RECT_F {
                left: rect.left + 10.0 * s,
                top: rect.top,
                right: rect.right - 20.0 * s,
                bottom: rect.bottom,
            },
            rgba(1.0, 1.0, 1.0, 0.95),
        );
        self.draw_text(
            if is_open { "▴" } else { "▾" },
            &self.fmt_val,
            D2D_RECT_F {
                left: rect.right - 20.0 * s,
                top: rect.top,
                right: rect.right - 4.0 * s,
                bottom: rect.bottom,
            },
            rgba(1.0, 1.0, 1.0, 0.72),
        );
        self.hits.push(SettingsHit {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            action: act,
        });
        if is_open {
            *open_anchor = Some((id, rect));
        }
    }

    fn draw_dropdown_popup(
        &mut self,
        anchor: D2D_RECT_F,
        items: &[(String, SettingsAction, bool)],
        hf: f32,
        accent: D2D1_COLOR_F,
    ) {
        if items.is_empty() {
            return;
        }
        let s = self.scale;
        let item_h = 28.0 * s;
        let pad = 4.0 * s;
        let menu_h = items.len() as f32 * item_h + pad * 2.0;
        let menu_w = (anchor.right - anchor.left).max(128.0 * s);
        let left = anchor.right - menu_w;
        let right = anchor.right;

        // Open downward by default; flip upward if it would overflow bottom of window
        let top = if anchor.bottom + 4.0 * s + menu_h <= hf - 10.0 * s {
            anchor.bottom + 4.0 * s
        } else {
            (anchor.top - 4.0 * s - menu_h).max(48.0 * s)
        };
        let bottom = top + menu_h;

        let menu_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            radiusX: 10.0 * s,
            radiusY: 10.0 * s,
        };
        unsafe {
            self.dc_rt.FillRoundedRectangle(
                &menu_rr,
                self.set_brush(rgba(0.085, 0.090, 0.120, 0.99)),
            );
            self.dc_rt.DrawRoundedRectangle(
                &menu_rr,
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.22)),
                1.0,
                None,
            );
        }

        for (idx, (label, act, selected)) in items.iter().enumerate() {
            let iy = top + pad + idx as f32 * item_h;
            let item_rect = D2D_RECT_F {
                left: left + pad,
                top: iy,
                right: right - pad,
                bottom: iy + item_h,
            };
            let hov = self.hovered == Some(*act);
            if *selected || hov {
                let bg = if *selected {
                    rgba(accent.r, accent.g, accent.b, if hov { 0.42 } else { 0.30 })
                } else {
                    rgba(1.0, 1.0, 1.0, 0.12)
                };
                unsafe {
                    self.dc_rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: item_rect,
                            radiusX: 6.0 * s,
                            radiusY: 6.0 * s,
                        },
                        self.set_brush(bg),
                    );
                }
            }
            self.draw_text(
                label,
                &self.fmt_label,
                D2D_RECT_F {
                    left: item_rect.left + 8.0 * s,
                    top: item_rect.top,
                    right: item_rect.right - 18.0 * s,
                    bottom: item_rect.bottom,
                },
                if *selected {
                    rgba(1.0, 1.0, 1.0, 0.98)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.84)
                },
            );
            if *selected {
                self.draw_text(
                    "✓",
                    &self.fmt_val,
                    D2D_RECT_F {
                        left: item_rect.right - 18.0 * s,
                        top: item_rect.top,
                        right: item_rect.right - 2.0 * s,
                        bottom: item_rect.bottom,
                    },
                    rgba(1.0, 1.0, 1.0, 0.96),
                );
            }
            self.hits.push(SettingsHit {
                left: item_rect.left,
                top: item_rect.top,
                right: item_rect.right,
                bottom: item_rect.bottom,
                action: *act,
            });
        }
    }

    fn draw_maximize_btn(&mut self, rect: D2D_RECT_F, maximized: bool) {
        let s = self.scale;
        let hov = self.hovered == Some(SettingsAction::ToggleMaximize);
        let bg = if hov {
            rgba(1.0, 1.0, 1.0, 0.16)
        } else {
            rgba(1.0, 1.0, 1.0, 0.08)
        };
        let fg = rgba(1.0, 1.0, 1.0, 0.92);
        let r = 8.0 * s;
        unsafe {
            self.dc_rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: r,
                    radiusY: r,
                },
                self.set_brush(bg),
            );
            let cx = (rect.left + rect.right) * 0.5;
            let cy = (rect.top + rect.bottom) * 0.5;
            let stroke = (1.3 * s).max(1.0);
            if maximized {
                let sz = 7.2 * s;
                let off = 2.0 * s;
                let back = D2D_RECT_F {
                    left: cx - sz * 0.5 + off * 0.5,
                    top: cy - sz * 0.5 - off * 0.5,
                    right: cx + sz * 0.5 + off * 0.5,
                    bottom: cy + sz * 0.5 - off * 0.5,
                };
                self.dc_rt
                    .DrawRectangle(&back, self.set_brush(fg), stroke, None);
                let front = D2D_RECT_F {
                    left: cx - sz * 0.5 - off * 0.5,
                    top: cy - sz * 0.5 + off * 0.5,
                    right: cx + sz * 0.5 - off * 0.5,
                    bottom: cy + sz * 0.5 + off * 0.5,
                };
                let fill_bg = if hov {
                    rgba(0.18, 0.19, 0.21, 1.0)
                } else {
                    rgba(0.10, 0.11, 0.13, 1.0)
                };
                self.dc_rt.FillRectangle(&front, self.set_brush(fill_bg));
                self.dc_rt
                    .DrawRectangle(&front, self.set_brush(fg), stroke, None);
            } else {
                let half = 4.5 * s;
                let sq = D2D_RECT_F {
                    left: cx - half,
                    top: cy - half,
                    right: cx + half,
                    bottom: cy + half,
                };
                self.dc_rt
                    .DrawRectangle(&sq, self.set_brush(fg), stroke, None);
            }
        }
        self.hits.push(SettingsHit {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            action: SettingsAction::ToggleMaximize,
        });
    }

    fn apply_slider_value(&self, kind: SliderKind, value: u32) -> bool {
        let mut g = self.shared.lock().unwrap();
        let s = Arc::make_mut(&mut g.settings);
        match kind {
            SliderKind::Scale => {
                let next = value.clamp(SCALE_MIN_PCT, SCALE_MAX_PCT);
                if s.island_scale_pct != next {
                    s.island_scale_pct = next;
                    return true;
                }
            }
            SliderKind::Opacity => {
                let next = value.clamp(OPACITY_MIN_PCT, OPACITY_MAX_PCT);
                if s.opacity_pct != next {
                    s.opacity_pct = next;
                    return true;
                }
            }
            SliderKind::FontSize => {
                let next = value.clamp(FONT_MIN_PX, FONT_MAX_PX);
                if s.lyrics_font_px != next {
                    s.lyrics_font_px = next;
                    return true;
                }
            }
        }
        false
    }

    fn paint(&mut self, hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32) {
        let s = self.scale;
        self.hits.clear();
        self.sliders.clear();

        let (settings, click_through, track_title, track_key, shown_source, sources) = {
            let g = self.shared.lock().unwrap();
            (
                Arc::clone(&g.settings),
                g.click_through,
                g.current_track_title.clone(),
                g.current_track_key.clone(),
                g.current_lyrics_source,
                g.lyrics_sources.clone(),
            )
        };

        let accent = match settings.accent_mode {
            AccentMode::Fixed([r, g, b]) => {
                rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
            }
            AccentMode::AlbumArt => rgba(0.45, 0.42, 0.98, 1.0),
        };

        unsafe {
            let rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            if self.dc_rt.BindDC(hdc, &rc).is_err() {
                return;
            }
            self.dc_rt.BeginDraw();
            self.dc_rt.Clear(Some(&rgba(0.039, 0.043, 0.055, 1.0)));

            let wf = w as f32;
            let hf = h as f32;

            // Outer 1px border
            self.dc_rt.DrawRectangle(
                &D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: wf - 0.5,
                    bottom: hf - 0.5,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.14)),
                1.0,
                None,
            );

            let maximized = IsZoomed(self.hwnd).as_bool();

            // Header bar (height 44*s)
            self.draw_text(
                "Auri Settings",
                &self.fmt_title,
                D2D_RECT_F {
                    left: 18.0 * s,
                    top: 8.0 * s,
                    right: wf - 84.0 * s,
                    bottom: 38.0 * s,
                },
                rgba(1.0, 1.0, 1.0, 0.96),
            );
            self.draw_maximize_btn(
                D2D_RECT_F {
                    left: wf - 70.0 * s,
                    top: 10.0 * s,
                    right: wf - 44.0 * s,
                    bottom: 34.0 * s,
                },
                maximized,
            );
            self.draw_pill_btn(
                D2D_RECT_F {
                    left: wf - 38.0 * s,
                    top: 10.0 * s,
                    right: wf - 12.0 * s,
                    bottom: 34.0 * s,
                },
                "×",
                SettingsAction::Close,
                false,
                accent,
            );

            // Header divider & left rail divider
            self.dc_rt.FillRectangle(
                &D2D_RECT_F {
                    left: 12.0 * s,
                    top: 44.0 * s,
                    right: wf - 12.0 * s,
                    bottom: 45.0 * s,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.08)),
            );
            let rail_w = 122.0 * s;
            self.dc_rt.FillRectangle(
                &D2D_RECT_F {
                    left: rail_w,
                    top: 54.0 * s,
                    right: rail_w + 1.0,
                    bottom: hf - 14.0 * s,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.08)),
            );

            // Left rail tabs
            for (idx, tab) in SettingsTab::ALL.iter().enumerate() {
                let top = (58.0 + idx as f32 * 36.0) * s;
                let r = D2D_RECT_F {
                    left: 12.0 * s,
                    top,
                    right: rail_w - 10.0 * s,
                    bottom: top + 30.0 * s,
                };
                let act = SettingsAction::SelectTab(*tab);
                let is_sel = self.tab == *tab;
                let hov = self.hovered == Some(act);
                let bg = if is_sel {
                    rgba(accent.r, accent.g, accent.b, 0.20)
                } else if hov {
                    rgba(1.0, 1.0, 1.0, 0.08)
                } else {
                    rgba(0.0, 0.0, 0.0, 0.0)
                };
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 8.0 * s,
                        radiusY: 8.0 * s,
                    },
                    self.set_brush(bg),
                );
                let fg = if is_sel {
                    rgba(1.0, 1.0, 1.0, 0.98)
                } else {
                    rgba(1.0, 1.0, 1.0, 0.60)
                };
                self.draw_text(
                    tab.label(),
                    &self.fmt_nav,
                    D2D_RECT_F {
                        left: r.left + 10.0 * s,
                        ..r
                    },
                    fg,
                );
                self.hits.push(SettingsHit {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                    action: act,
                });
            }

            // Quit Spotybuds button at bottom of left rail
            self.draw_pill_btn(
                D2D_RECT_F {
                    left: 12.0 * s,
                    top: hf - 42.0 * s,
                    right: rail_w - 10.0 * s,
                    bottom: hf - 14.0 * s,
                },
                "Quit App",
                SettingsAction::QuitApp,
                false,
                accent,
            );

            // Right content area
            let cl = rail_w + 16.0 * s;
            let cr = (wf - 18.0 * s).min(cl + 760.0 * s);
            let mut y = 58.0 * s;
            let row_h = 44.0 * s;
            let mut open_anchor: Option<(DropdownId, D2D_RECT_F)> = None;

            match self.tab {
                SettingsTab::Behavior => {
                    self.draw_row_label(
                        cl,
                        y,
                        cr - 160.0 * s,
                        "Startup",
                        "Choose whether Auri starts with Windows, or launches automatically whenever Spotify opens or media plays.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 154.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.startup_mode.label(),
                        DropdownId::StartupMode,
                        accent,
                        &mut open_anchor,
                    );
                    y += row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 120.0 * s,
                        "Expand trigger",
                        "Choose whether the closed pill expands into the full player on hover or only when clicked.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 110.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.expand_trigger.label(),
                        DropdownId::ExpandTrigger,
                        accent,
                        &mut open_anchor,
                    );
                    y += row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 90.0 * s,
                        "Hide when nothing plays",
                        "Automatically hides the Dynamic Island when no media is playing.",
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 72.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        if settings.hide_when_idle { "On" } else { "Off" },
                        SettingsAction::ToggleHideIdle,
                        settings.hide_when_idle,
                        accent,
                    );
                    y += row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 110.0 * s,
                        "Click-through (Ctrl+Alt+L)",
                        "Lets mouse clicks pass through the island so it never blocks games or apps. Press Ctrl+Alt+L anytime to toggle.",
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 92.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        if click_through { "Locked" } else { "Clickable" },
                        SettingsAction::ToggleClickThrough,
                        click_through,
                        accent,
                    );

                    // Exclusive fullscreen help text (required by constraints)
                    self.draw_text(
                        "Note: Exclusive fullscreen games draw directly to the display and are unsupported. Switch games to Borderless Fullscreen so Auri stays visible on top.",
                        &self.fmt_hint,
                        D2D_RECT_F {
                            left: cl,
                            top: hf - 74.0 * s,
                            right: cr,
                            bottom: hf - 14.0 * s,
                        },
                        rgba(1.0, 1.0, 1.0, 0.50),
                    );
                }
                SettingsTab::Appearance => {
                    let a_row_h = 38.0 * s;
                    let (mon, mon_count) = get_monitor(settings.monitor_index);
                    let mon_idx_clamped = settings.monitor_index.min(mon_count.saturating_sub(1));
                    self.draw_row_label(
                        cl,
                        y,
                        cr - 150.0 * s,
                        "Monitor",
                        "Choose which display monitor the Dynamic Island appears on.",
                    );
                    self.draw_stepper(
                        cr,
                        y,
                        &format!("{} / {} ({}%)", mon_idx_clamped + 1, mon_count, (mon.dpi_scale * 100.0).round() as i32),
                        SettingsAction::PrevMonitor,
                        SettingsAction::NextMonitor,
                        accent,
                    );
                    y += a_row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 140.0 * s,
                        "Position",
                        "Dock the island along the top or bottom edge, or switch to Floating to drag it freely anywhere.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 134.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.island_position.label(),
                        DropdownId::Position,
                        accent,
                        &mut open_anchor,
                    );
                    y += a_row_h;

                    self.draw_slider_row(
                        cl,
                        cr,
                        y,
                        "Island size",
                        "Scales the overall size of the Dynamic Island (50% to 250%).",
                        settings.island_scale_pct,
                        SCALE_MIN_PCT,
                        SCALE_MAX_PCT,
                        &format!("{}%", settings.island_scale_pct),
                        SliderKind::Scale,
                        SettingsAction::ScaleMinus,
                        SettingsAction::ScalePlus,
                        accent,
                    );
                    y += a_row_h;

                    self.draw_slider_row(
                        cl,
                        cr,
                        y,
                        "Opacity",
                        "Adjusts the transparency of the Dynamic Island background.",
                        settings.opacity_pct,
                        OPACITY_MIN_PCT,
                        OPACITY_MAX_PCT,
                        &format!("{}%", settings.opacity_pct),
                        SliderKind::Opacity,
                        SettingsAction::OpacityMinus,
                        SettingsAction::OpacityPlus,
                        accent,
                    );
                    y += a_row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 140.0 * s,
                        "Background style",
                        "Choose the island background: lively Animated aurora, subtle Ambient glow, or clean Solid dark.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 134.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.bg_effect.label(),
                        DropdownId::BgEffect,
                        accent,
                        &mut open_anchor,
                    );
                    y += a_row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 140.0 * s,
                        "Player layout",
                        "Choose how the expanded island is arranged: Side by side, Classic stacked, or Lyrics bar.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 134.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.player_layout.label(),
                        DropdownId::PlayerLayout,
                        accent,
                        &mut open_anchor,
                    );
                    y += a_row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 140.0 * s,
                        "Closed pill",
                        "Choose the compact pill style: Lyrics (1 line), Karaoke (active + next preview), or Minimal (title only).",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 134.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.pill_style.label(),
                        DropdownId::PillStyle,
                        accent,
                        &mut open_anchor,
                    );
                    y += a_row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 100.0 * s,
                        "Accent color",
                        "Automatically match the current song's album art color, or pick a fixed preset swatch below.",
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 92.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        "Album art",
                        SettingsAction::ToggleAlbumAccent,
                        matches!(settings.accent_mode, AccentMode::AlbumArt),
                        accent,
                    );
                    y += 38.0 * s;

                    // 6 fixed color swatches
                    for (idx, (rgb, _name)) in ACCENT_PRESETS.iter().enumerate() {
                        let cx = cl + 14.0 * s + idx as f32 * 32.0 * s;
                        let cy = y + 12.0 * s;
                        let col = rgba(rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0, 1.0);
                        let is_sel = settings.accent_mode == AccentMode::Fixed(*rgb);
                        self.dc_rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: cx, y: cy },
                                radiusX: 10.0 * s,
                                radiusY: 10.0 * s,
                            },
                            self.set_brush(col),
                        );
                        if is_sel {
                            self.dc_rt.DrawEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F { x: cx, y: cy },
                                    radiusX: 12.5 * s,
                                    radiusY: 12.5 * s,
                                },
                                self.set_brush(rgba(1.0, 1.0, 1.0, 0.96)),
                                1.8 * s,
                                None,
                            );
                        }
                        self.hits.push(SettingsHit {
                            left: cx - 13.0 * s,
                            top: cy - 13.0 * s,
                            right: cx + 13.0 * s,
                            bottom: cy + 13.0 * s,
                            action: SettingsAction::SelectFixedAccent(idx),
                        });
                    }
                }
                SettingsTab::Lyrics => {
                    self.draw_row_label(
                        cl,
                        y,
                        cr - 130.0 * s,
                        "Romanization",
                        "Display original script, Romanized/Pinyin pronunciation, or Both together for JP, KR, and ZH songs.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 120.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.romaji_mode.label(),
                        DropdownId::RomajiMode,
                        accent,
                        &mut open_anchor,
                    );
                    y += row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 130.0 * s,
                        "Karaoke effect",
                        "Choose the live highlight animation applied to each word or line as it is sung.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 120.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        settings.karaoke_effect.label(),
                        DropdownId::KaraokeEffect,
                        accent,
                        &mut open_anchor,
                    );
                    y += row_h;

                    self.draw_slider_row(
                        cl,
                        cr,
                        y,
                        "Font size",
                        "Adjusts the text size of lyrics across both the closed pill and expanded island.",
                        settings.lyrics_font_px,
                        FONT_MIN_PX,
                        FONT_MAX_PX,
                        &format!("{}px", settings.lyrics_font_px),
                        SliderKind::FontSize,
                        SettingsAction::FontMinus,
                        SettingsAction::FontPlus,
                        accent,
                    );
                    y += row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 180.0 * s,
                        "Global offset",
                        "Shifts lyric timing earlier (-) or later (+) for all songs to compensate for Bluetooth or speaker delay.",
                    );
                    self.draw_stepper(
                        cr - 48.0 * s,
                        y,
                        &format!("{:+.1}s", settings.offset_ms as f32 / 1000.0),
                        SettingsAction::GlobalOffsetMinus,
                        SettingsAction::GlobalOffsetPlus,
                        accent,
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 42.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        "Reset",
                        SettingsAction::GlobalOffsetReset,
                        false,
                        accent,
                    );
                    y += row_h;

                    let song_off = settings.song_offsets.get(&track_key).copied().unwrap_or(0);
                    let song_lbl = if track_title.is_empty() {
                        "This song (none playing)".to_string()
                    } else {
                        format!("Song: {track_title}")
                    };
                    self.draw_row_label(
                        cl,
                        y,
                        cr - 180.0 * s,
                        &song_lbl,
                        "Fine-tunes lyric timing for the currently playing song only, saved per track.",
                    );
                    self.draw_stepper(
                        cr - 48.0 * s,
                        y,
                        &format!("{:+.1}s", song_off as f32 / 1000.0),
                        SettingsAction::SongOffsetMinus,
                        SettingsAction::SongOffsetPlus,
                        accent,
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 42.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        "Reset",
                        SettingsAction::SongOffsetReset,
                        false,
                        accent,
                    );
                    y += row_h;

                    let chosen_source = settings.lyrics_choices.get(&track_key).copied();
                    let source_btn_lbl = match (chosen_source, shown_source) {
                        (Some(src), _) => src.label().to_string(),
                        (None, Some(src)) => format!("Auto ({})", src.label()),
                        (None, None) => "Auto".to_string(),
                    };
                    self.draw_row_label(
                        cl,
                        y,
                        cr - 150.0 * s,
                        "Lyrics source",
                        "Choose which lyrics provider to use for this song, or keep Auto to pick the most accurate synced source.",
                    );
                    self.draw_dropdown_btn(
                        D2D_RECT_F {
                            left: cr - 144.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        &source_btn_lbl,
                        DropdownId::LyricsSource,
                        accent,
                        &mut open_anchor,
                    );
                }
                SettingsTab::Source => {
                    self.draw_row_label(
                        cl,
                        y,
                        cr - 110.0 * s,
                        "Spotify only",
                        "Tracks only Spotify playback (supports Spicetify bridge for realtime clock & lyrics).",
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 92.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        if settings.media_source == MediaSource::SpotifyOnly {
                            "Selected"
                        } else {
                            "Select"
                        },
                        SettingsAction::SetSourceSpotify,
                        settings.media_source == MediaSource::SpotifyOnly,
                        accent,
                    );
                    y += row_h;

                    self.draw_row_label(
                        cl,
                        y,
                        cr - 110.0 * s,
                        "Any media player",
                        "Tracks any Windows media player (Spotify, YouTube, browser, or local MP3 players) via Windows Media Controls.",
                    );
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 92.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        if settings.media_source == MediaSource::AnyPlayer {
                            "Selected"
                        } else {
                            "Select"
                        },
                        SettingsAction::SetSourceAny,
                        settings.media_source == MediaSource::AnyPlayer,
                        accent,
                    );
                    y += row_h;

                    self.draw_text(
                        "Reads track title, playback state, and album art locally from Windows Media Controls (SMTC) with no login required.",
                        &self.fmt_hint,
                        D2D_RECT_F {
                            left: cl,
                            top: y + 8.0 * s,
                            right: cr,
                            bottom: y + 60.0 * s,
                        },
                        rgba(1.0, 1.0, 1.0, 0.48),
                    );
                }
            }

            // Draw open dropdown menu on top of all rows
            if let Some((dd, anchor)) = open_anchor {
                let items: Vec<(String, SettingsAction, bool)> = match dd {
                    DropdownId::StartupMode => [
                        StartupMode::Off,
                        StartupMode::AtLogin,
                        StartupMode::WhenMediaPlays,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            SettingsAction::SetStartupMode(v),
                            settings.startup_mode == v,
                        )
                    })
                    .collect(),
                    DropdownId::ExpandTrigger => [ExpandTrigger::Hover, ExpandTrigger::Click]
                        .into_iter()
                        .map(|v| {
                            (
                                v.label().to_string(),
                                SettingsAction::SetExpandTrigger(v),
                                settings.expand_trigger == v,
                            )
                        })
                        .collect(),
                    DropdownId::Position => [
                        HorizontalAlign::Left,
                        HorizontalAlign::Center,
                        HorizontalAlign::Right,
                        HorizontalAlign::BottomLeft,
                        HorizontalAlign::BottomCenter,
                        HorizontalAlign::BottomRight,
                        HorizontalAlign::Floating,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            SettingsAction::SetPosition(v),
                            settings.island_position == v,
                        )
                    })
                    .collect(),
                    DropdownId::BgEffect => [
                        BgEffect::Animated,
                        BgEffect::Ambient,
                        BgEffect::Solid,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            SettingsAction::SetBgEffect(v),
                            settings.bg_effect == v,
                        )
                    })
                    .collect(),
                    DropdownId::PlayerLayout => [
                        PlayerLayout::SideBySide,
                        PlayerLayout::Classic,
                        PlayerLayout::LyricsBar,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            SettingsAction::SetPlayerLayout(v),
                            settings.player_layout == v,
                        )
                    })
                    .collect(),
                    DropdownId::PillStyle => [
                        PillStyle::Lyrics,
                        PillStyle::Karaoke,
                        PillStyle::MinimalArt,
                    ]
                        .into_iter()
                        .map(|v| {
                            (
                                v.label().to_string(),
                                SettingsAction::SetPillStyle(v),
                                settings.pill_style == v,
                            )
                        })
                        .collect(),
                    DropdownId::RomajiMode => [
                        RomajiMode::Both,
                        RomajiMode::Romaji,
                        RomajiMode::Original,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            SettingsAction::SetRomaji(v),
                            settings.romaji_mode == v,
                        )
                    })
                    .collect(),
                    DropdownId::KaraokeEffect => [
                        KaraokeEffect::Glow,
                        KaraokeEffect::Bounce,
                        KaraokeEffect::Sweep,
                        KaraokeEffect::Highlight,
                        KaraokeEffect::LineFocus,
                        KaraokeEffect::Fade,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            v.label().to_string(),
                            SettingsAction::SetKaraokeEffect(v),
                            settings.karaoke_effect == v,
                        )
                    })
                    .collect(),
                    DropdownId::LyricsSource => {
                        let chosen = settings.lyrics_choices.get(&track_key).copied();
                        let mut list = vec![(
                            "Auto".to_string(),
                            SettingsAction::SetLyricsSource(None),
                            chosen.is_none(),
                        )];
                        for src in &sources {
                            list.push((
                                src.label().to_string(),
                                SettingsAction::SetLyricsSource(Some(*src)),
                                chosen == Some(*src),
                            ));
                        }
                        list
                    }
                };
                self.draw_dropdown_popup(anchor, &items, hf, accent);
            }

            if self.tooltip_ready && self.open_dropdown.is_none() {
                self.draw_tooltip(wf, hf, maximized);
            }

            let _ = self.dc_rt.EndDraw(None, None);
        }
    }

    fn draw_row_label(
        &mut self,
        left: f32,
        top: f32,
        right: f32,
        label: &str,
        info: &'static str,
    ) {
        let s = self.scale;
        let icon_d = 11.0 * s;
        let icon_gap = 5.0 * s;
        let max_text_w = (right - left - icon_d - icon_gap - 2.0 * s).max(20.0 * s);

        let text_w = unsafe {
            let wtext: Vec<u16> = label.encode_utf16().collect();
            self.dw
                .CreateTextLayout(&wtext, &self.fmt_label, max_text_w, 30.0 * s)
                .ok()
                .and_then(|layout| {
                    let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                    layout.GetMetrics(&mut m).ok().map(|()| m.width)
                })
                .unwrap_or(max_text_w)
                .min(max_text_w)
        };

        self.draw_text(
            label,
            &self.fmt_label,
            D2D_RECT_F {
                left,
                top: top + 2.0 * s,
                right: left + max_text_w,
                bottom: top + 32.0 * s,
            },
            rgba(1.0, 1.0, 1.0, 0.88),
        );

        let act = SettingsAction::InfoTip(info);
        let hov = self.hovered == Some(act);
        let cx = left + text_w + icon_gap + icon_d * 0.5;
        let cy = top + 17.5 * s;
        let r = icon_d * 0.5;
        let col = if hov {
            rgba(1.0, 1.0, 1.0, 0.58)
        } else {
            rgba(1.0, 1.0, 1.0, 0.34)
        };
        unsafe {
            self.dc_rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                self.set_brush(col),
                0.95 * s,
                None,
            );
            // Matte vector "i" centered inside the ring (pixel-aligned at every DPI)
            self.dc_rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx,
                        y: cy - 2.2 * s,
                    },
                    radiusX: 0.75 * s,
                    radiusY: 0.75 * s,
                },
                self.set_brush(col),
            );
            self.dc_rt.DrawLine(
                D2D_POINT_2F {
                    x: cx,
                    y: cy - 0.5 * s,
                },
                D2D_POINT_2F {
                    x: cx,
                    y: cy + 2.7 * s,
                },
                self.set_brush(col),
                1.1 * s,
                None,
            );
        }
        self.hits.push(SettingsHit {
            left: cx - r - 4.0 * s,
            top: cy - r - 4.0 * s,
            right: cx + r + 4.0 * s,
            bottom: cy + r + 4.0 * s,
            action: act,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider_row(
        &mut self,
        cl: f32,
        cr: f32,
        top: f32,
        label: &str,
        info: &'static str,
        value: u32,
        min: u32,
        max: u32,
        value_label: &str,
        kind: SliderKind,
        minus: SettingsAction,
        plus: SettingsAction,
        accent: D2D1_COLOR_F,
    ) {
        let s = self.scale;
        self.draw_row_label(cl, top, cl + 114.0 * s, label, info);

        let track_left = cl + 120.0 * s;
        let track_right = (cr - 118.0 * s).max(track_left + 40.0 * s);
        let cy = top + 17.0 * s;
        let track_h = 4.0 * s;
        let track_r = track_h * 0.5;
        let span = (max - min).max(1) as f32;
        let t = ((value.clamp(min, max) - min) as f32 / span).clamp(0.0, 1.0);
        let thumb_x = track_left + t * (track_right - track_left);
        let is_active = self.dragging_slider.map(|d| d.kind) == Some(kind)
            || self.hovered_slider == Some(kind);

        unsafe {
            self.dc_rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: track_left,
                        top: cy - track_r,
                        right: track_right,
                        bottom: cy + track_r,
                    },
                    radiusX: track_r,
                    radiusY: track_r,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.14)),
            );
            if thumb_x > track_left + 0.5 {
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: track_left,
                            top: cy - track_r,
                            right: thumb_x,
                            bottom: cy + track_r,
                        },
                        radiusX: track_r,
                        radiusY: track_r,
                    },
                    self.set_brush(accent),
                );
            }
            if is_active {
                self.dc_rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: thumb_x, y: cy },
                        radiusX: 10.0 * s,
                        radiusY: 10.0 * s,
                    },
                    self.set_brush(rgba(accent.r, accent.g, accent.b, 0.28)),
                );
            }
            let thumb_r = if is_active { 7.0 * s } else { 6.0 * s };
            self.dc_rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: thumb_x, y: cy },
                    radiusX: thumb_r,
                    radiusY: thumb_r,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.98)),
            );
        }

        self.sliders.push(SliderHit {
            kind,
            track_left,
            track_right,
            top: top + 2.0 * s,
            bottom: top + 32.0 * s,
            min,
            max,
        });

        self.draw_pill_btn(
            D2D_RECT_F {
                left: cr - 108.0 * s,
                top: top + 4.0 * s,
                right: cr - 84.0 * s,
                bottom: top + 30.0 * s,
            },
            "−",
            minus,
            false,
            accent,
        );
        self.draw_text(
            value_label,
            &self.fmt_val,
            D2D_RECT_F {
                left: cr - 82.0 * s,
                top: top + 4.0 * s,
                right: cr - 26.0 * s,
                bottom: top + 30.0 * s,
            },
            rgba(1.0, 1.0, 1.0, 0.92),
        );
        self.draw_pill_btn(
            D2D_RECT_F {
                left: cr - 24.0 * s,
                top: top + 4.0 * s,
                right: cr,
                bottom: top + 30.0 * s,
            },
            "+",
            plus,
            false,
            accent,
        );
    }

    fn draw_tooltip(&self, wf: f32, hf: f32, maximized: bool) {
        let Some(act) = self.hovered else {
            return;
        };
        let Some(hit) = self.hits.iter().find(|h| h.action == act) else {
            return;
        };
        let s = self.scale;
        let pad = 8.0 * s;

        match act {
            SettingsAction::ToggleMaximize | SettingsAction::Close => {
                let label = if act == SettingsAction::Close {
                    "Close"
                } else if maximized {
                    "Restore"
                } else {
                    "Maximize"
                };
                let tip_w = (label.len() as f32 * 5.4 + 12.0) * s;
                let tip_h = 18.0 * s;
                let cx = (hit.left + hit.right) * 0.5;
                let left = (cx - tip_w * 0.5).clamp(pad, (wf - pad - tip_w).max(pad));
                let top = hit.bottom + 4.0 * s;
                let rect = D2D_RECT_F {
                    left,
                    top,
                    right: left + tip_w,
                    bottom: top + tip_h,
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: 3.5 * s,
                    radiusY: 3.5 * s,
                };
                unsafe {
                    self.dc_rt
                        .FillRoundedRectangle(&rr, self.set_brush(rgba(0.11, 0.115, 0.14, 0.96)));
                    self.dc_rt.DrawRoundedRectangle(
                        &rr,
                        self.set_brush(rgba(1.0, 1.0, 1.0, 0.24)),
                        1.0,
                        None,
                    );
                }
                self.draw_text(label, &self.fmt_tooltip, rect, rgba(1.0, 1.0, 1.0, 0.94));
            }
            SettingsAction::InfoTip(desc) => {
                let max_text_w = (260.0 * s).min((wf - 36.0 * s).max(120.0 * s));
                let wtext: Vec<u16> = desc.encode_utf16().collect();
                let (measured_w, measured_h) = unsafe {
                    self.dw
                        .CreateTextLayout(&wtext, &self.fmt_hint, max_text_w, 160.0 * s)
                        .ok()
                        .and_then(|layout| {
                            let mut m =
                                windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                            layout.GetMetrics(&mut m).ok().map(|()| (m.width, m.height))
                        })
                        .unwrap_or((max_text_w, 32.0 * s))
                };
                let pad_x = 10.0 * s;
                let pad_y = 7.0 * s;
                let tip_w = (measured_w.ceil() + pad_x * 2.0).min(wf - pad * 2.0);
                let tip_h = measured_h.ceil() + pad_y * 2.0;
                let left = (hit.left - 4.0 * s).clamp(pad, (wf - pad - tip_w).max(pad));
                let mut top = hit.bottom + 6.0 * s;
                if top + tip_h > hf - pad {
                    top = (hit.top - 6.0 * s - tip_h).max(pad);
                }
                let rect = D2D_RECT_F {
                    left,
                    top,
                    right: left + tip_w,
                    bottom: top + tip_h,
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: 7.0 * s,
                    radiusY: 7.0 * s,
                };
                unsafe {
                    self.dc_rt
                        .FillRoundedRectangle(&rr, self.set_brush(rgba(0.11, 0.115, 0.15, 0.98)));
                    self.dc_rt.DrawRoundedRectangle(
                        &rr,
                        self.set_brush(rgba(1.0, 1.0, 1.0, 0.24)),
                        1.0,
                        None,
                    );
                }
                self.draw_text(
                    desc,
                    &self.fmt_hint,
                    D2D_RECT_F {
                        left: rect.left + pad_x,
                        top: rect.top + pad_y,
                        right: rect.right - pad_x,
                        bottom: rect.bottom - pad_y,
                    },
                    rgba(1.0, 1.0, 1.0, 0.94),
                );
            }
            _ => {}
        }
    }

    fn draw_stepper(
        &mut self,
        right: f32,
        top: f32,
        value_label: &str,
        minus: SettingsAction,
        plus: SettingsAction,
        accent: D2D1_COLOR_F,
    ) {
        let s = self.scale;
        self.draw_pill_btn(
            D2D_RECT_F {
                left: right - 126.0 * s,
                top: top + 4.0 * s,
                right: right - 100.0 * s,
                bottom: top + 30.0 * s,
            },
            "−",
            minus,
            false,
            accent,
        );
        self.draw_text(
            value_label,
            &self.fmt_val,
            D2D_RECT_F {
                left: right - 98.0 * s,
                top: top + 4.0 * s,
                right: right - 28.0 * s,
                bottom: top + 30.0 * s,
            },
            rgba(1.0, 1.0, 1.0, 0.92),
        );
        self.draw_pill_btn(
            D2D_RECT_F {
                left: right - 26.0 * s,
                top: top + 4.0 * s,
                right,
                bottom: top + 30.0 * s,
            },
            "+",
            plus,
            false,
            accent,
        );
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCPAINT => LRESULT(0),
        WM_NCACTIVATE => LRESULT(1),
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = SETTINGS_WIN.with(|c| c.borrow().as_ref().map(|w| w.scale).unwrap_or(1.0));
            mmi.ptMinTrackSize.x = (480.0 * scale).round() as i32;
            mmi.ptMinTrackSize.y = (450.0 * scale).round() as i32;

            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let x = (screen_x - rc.left) as f32;
                let y = (screen_y - rc.top) as f32;
                let w = (rc.right - rc.left) as f32;
                let h = (rc.bottom - rc.top) as f32;
                let maximized = IsZoomed(hwnd).as_bool();

                let (scale, on_hit) = SETTINGS_WIN.with(|c| {
                    if let Some(win) = c.borrow().as_ref() {
                        let pad = 8.0 * win.scale;
                        let hit = win.hits.iter().any(|h| h.contains(x, y))
                            || win.sliders.iter().any(|sl| sl.contains(x, y, pad));
                        (win.scale, hit)
                    } else {
                        (1.0, false)
                    }
                });

                if !maximized {
                    let b = (7.0 * scale).max(6.0);
                    let left = x < b;
                    let right = x >= w - b;
                    let top = y < b;
                    let bottom = y >= h - b;
                    if top && left {
                        return LRESULT(HTTOPLEFT as isize);
                    }
                    if top && right {
                        return LRESULT(HTTOPRIGHT as isize);
                    }
                    if bottom && left {
                        return LRESULT(HTBOTTOMLEFT as isize);
                    }
                    if bottom && right {
                        return LRESULT(HTBOTTOMRIGHT as isize);
                    }
                    if left {
                        return LRESULT(HTLEFT as isize);
                    }
                    if right {
                        return LRESULT(HTRIGHT as isize);
                    }
                    if top {
                        return LRESULT(HTTOP as isize);
                    }
                    if bottom {
                        return LRESULT(HTBOTTOM as isize);
                    }
                }

                if y <= 44.0 * scale && !on_hit {
                    return LRESULT(HTCAPTION as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_NCMOUSEMOVE => {
            let mut changed = false;
            SETTINGS_WIN.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    if win.hovered.is_some() || win.hovered_slider.is_some() || win.tooltip_ready {
                        let _ = KillTimer(hwnd, TIMER_SETTINGS_TOOLTIP);
                        win.hovered = None;
                        win.tooltip_ready = false;
                        win.hovered_slider = None;
                        changed = true;
                    }
                }
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SETTINGS_TOOLTIP {
                let _ = KillTimer(hwnd, TIMER_SETTINGS_TOOLTIP);
                let mut show = false;
                SETTINGS_WIN.with(|c| {
                    if let Some(win) = c.borrow_mut().as_mut() {
                        if matches!(
                            win.hovered,
                            Some(
                                SettingsAction::ToggleMaximize
                                    | SettingsAction::Close
                                    | SettingsAction::InfoTip(_)
                            )
                        ) {
                            win.tooltip_ready = true;
                            show = true;
                        }
                    }
                });
                if show {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            SETTINGS_WIN.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.paint(hdc, rc.right - rc.left, rc.bottom - rc.top);
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut changed = false;
            let mut notify_island: Option<HWND> = None;
            SETTINGS_WIN.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    if let Some(sl) = win.dragging_slider {
                        let val =
                            slider_value_from_x(x, sl.track_left, sl.track_right, sl.min, sl.max);
                        if win.apply_slider_value(sl.kind, val) {
                            changed = true;
                            notify_island = Some(win.island_hwnd);
                        }
                        return;
                    }
                    let pad = 8.0 * win.scale;
                    let next = win.hits.iter().rev().find(|h| h.contains(x, y)).map(|h| h.action);
                    let next_sl = if win.open_dropdown.is_none() {
                        win.sliders
                            .iter()
                            .find(|sl| sl.contains(x, y, pad))
                            .map(|sl| sl.kind)
                    } else {
                        None
                    };
                    if next != win.hovered || next_sl != win.hovered_slider {
                        if next != win.hovered {
                            win.tooltip_ready = false;
                            let _ = KillTimer(hwnd, TIMER_SETTINGS_TOOLTIP);
                            if matches!(
                                next,
                                Some(
                                    SettingsAction::ToggleMaximize
                                        | SettingsAction::Close
                                        | SettingsAction::InfoTip(_)
                                )
                            ) {
                                let _ = SetTimer(
                                    hwnd,
                                    TIMER_SETTINGS_TOOLTIP,
                                    TOOLTIP_DELAY_MS,
                                    None,
                                );
                            }
                        }
                        win.hovered = next;
                        win.hovered_slider = next_sl;
                        changed = true;
                    }
                }
            });
            if let Some(island) = notify_island {
                let _ = PostMessageW(island, WM_APP_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
            }
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            let mut ended = false;
            SETTINGS_WIN.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    if win.dragging_slider.take().is_some() {
                        let saved = Arc::clone(&win.shared.lock().unwrap().settings);
                        (win.callbacks.save_settings)(&saved);
                        ended = true;
                    }
                }
            });
            if ended {
                if msg == WM_LBUTTONUP {
                    let _ = ReleaseCapture();
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let x = pt.x as f32;
            let y = pt.y as f32;
            let step: i32 = if delta > 0 { 1 } else { -1 };

            let notify = SETTINGS_WIN.with(|c| {
                let mut b = c.borrow_mut();
                let win = b.as_mut()?;
                if win.open_dropdown.is_some() {
                    return None;
                }
                let pad = 8.0 * win.scale;
                let sl = win
                    .sliders
                    .iter()
                    .find(|sl| sl.contains(x, y, pad) || (y >= sl.top && y <= sl.bottom))
                    .copied()?;
                let cur = {
                    let g = win.shared.lock().unwrap();
                    match sl.kind {
                        SliderKind::Scale => g.settings.island_scale_pct,
                        SliderKind::Opacity => g.settings.opacity_pct,
                        SliderKind::FontSize => g.settings.lyrics_font_px,
                    }
                };
                let next = (cur as i32 + step).clamp(sl.min as i32, sl.max as i32) as u32;
                if win.apply_slider_value(sl.kind, next) {
                    let saved = Arc::clone(&win.shared.lock().unwrap().settings);
                    (win.callbacks.save_settings)(&saved);
                    return Some(win.island_hwnd);
                }
                None
            });
            if let Some(island) = notify {
                let _ = PostMessageW(island, WM_APP_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;

            enum Outcome {
                None,
                StartSlider(HWND),
                ToggleMaximize,
                Close,
                QuitApp(HWND),
                Repaint(HWND, bool),
            }

            let outcome = SETTINGS_WIN.with(|c| {
                let mut b = c.borrow_mut();
                let Some(win) = b.as_mut() else {
                    return Outcome::None;
                };
                let _ = KillTimer(hwnd, TIMER_SETTINGS_TOOLTIP);
                win.tooltip_ready = false;
                if let Some(hit) = win.hits.iter().rev().find(|h| h.contains(x, y)) {
                    let act = hit.action;
                    if act == SettingsAction::ToggleMaximize {
                        return Outcome::ToggleMaximize;
                    }
                    if act == SettingsAction::Close {
                        return Outcome::Close;
                    }
                    if matches!(act, SettingsAction::InfoTip(_)) {
                        return Outcome::None;
                    }
                    if act == SettingsAction::QuitApp {
                        return Outcome::QuitApp(win.island_hwnd);
                    }
                    if let SettingsAction::SelectTab(tab) = act {
                        win.tab = tab;
                        win.open_dropdown = None;
                        return Outcome::Repaint(win.island_hwnd, false);
                    }
                    if let SettingsAction::ToggleDropdown(dd) = act {
                        win.open_dropdown = if win.open_dropdown == Some(dd) {
                            None
                        } else {
                            Some(dd)
                        };
                        return Outcome::Repaint(win.island_hwnd, false);
                    }
                    if act == SettingsAction::ToggleClickThrough {
                        win.open_dropdown = None;
                        return Outcome::Repaint(win.island_hwnd, true);
                    }

                    win.open_dropdown = None;
                    let mut startup_change: Option<StartupMode> = None;
                    let saved_copy = {
                        let mut g = win.shared.lock().unwrap();
                        let track_key = g.current_track_key.clone();
                        let s = Arc::make_mut(&mut g.settings);
                        match act {
                            SettingsAction::SetStartupMode(mode) => {
                                s.set_startup_mode(mode);
                                startup_change = Some(mode);
                            }
                            SettingsAction::SetExpandTrigger(v) => {
                                s.expand_trigger = v;
                            }
                            SettingsAction::ToggleHideIdle => {
                                s.hide_when_idle = !s.hide_when_idle;
                            }
                            SettingsAction::PrevMonitor => {
                                let (_, count) = get_monitor(0);
                                if count > 1 {
                                    s.monitor_index = (s.monitor_index + count - 1) % count;
                                    if s.island_position.is_floating() {
                                        s.floating_pos = None;
                                    }
                                }
                            }
                            SettingsAction::NextMonitor => {
                                let (_, count) = get_monitor(0);
                                if count > 1 {
                                    s.monitor_index = (s.monitor_index + 1) % count;
                                    if s.island_position.is_floating() {
                                        s.floating_pos = None;
                                    }
                                }
                            }
                            SettingsAction::SetPosition(v) => {
                                s.island_position = v;
                            }
                            SettingsAction::ScaleMinus => {
                                s.island_scale_pct = s
                                    .island_scale_pct
                                    .saturating_sub(SCALE_STEP_PCT)
                                    .clamp(SCALE_MIN_PCT, SCALE_MAX_PCT);
                            }
                            SettingsAction::ScalePlus => {
                                s.island_scale_pct = s
                                    .island_scale_pct
                                    .saturating_add(SCALE_STEP_PCT)
                                    .clamp(SCALE_MIN_PCT, SCALE_MAX_PCT);
                            }
                            SettingsAction::OpacityMinus => {
                                s.opacity_pct = s
                                    .opacity_pct
                                    .saturating_sub(OPACITY_STEP_PCT)
                                    .clamp(OPACITY_MIN_PCT, OPACITY_MAX_PCT);
                            }
                            SettingsAction::OpacityPlus => {
                                s.opacity_pct = s
                                    .opacity_pct
                                    .saturating_add(OPACITY_STEP_PCT)
                                    .clamp(OPACITY_MIN_PCT, OPACITY_MAX_PCT);
                            }
                            SettingsAction::ToggleAlbumAccent => {
                                s.accent_mode = AccentMode::AlbumArt;
                            }
                            SettingsAction::SelectFixedAccent(idx) => {
                                if let Some((rgb, _)) = ACCENT_PRESETS.get(idx) {
                                    s.accent_mode = AccentMode::Fixed(*rgb);
                                }
                            }
                            SettingsAction::SetBgEffect(v) => {
                                s.bg_effect = v;
                            }
                            SettingsAction::SetPlayerLayout(v) => {
                                s.player_layout = v;
                            }
                            SettingsAction::SetPillStyle(v) => {
                                s.pill_style = v;
                            }
                            SettingsAction::SetRomaji(v) => {
                                s.romaji_mode = v;
                            }
                            SettingsAction::SetKaraokeEffect(v) => {
                                s.karaoke_effect = v;
                            }
                            SettingsAction::FontMinus => {
                                s.lyrics_font_px = s
                                    .lyrics_font_px
                                    .saturating_sub(1)
                                    .clamp(FONT_MIN_PX, FONT_MAX_PX);
                            }
                            SettingsAction::FontPlus => {
                                s.lyrics_font_px = s
                                    .lyrics_font_px
                                    .saturating_add(1)
                                    .clamp(FONT_MIN_PX, FONT_MAX_PX);
                            }
                            SettingsAction::GlobalOffsetMinus => {
                                s.adjust_offset(-OFFSET_STEP_MS);
                            }
                            SettingsAction::GlobalOffsetPlus => {
                                s.adjust_offset(OFFSET_STEP_MS);
                            }
                            SettingsAction::GlobalOffsetReset => {
                                s.offset_ms = 0;
                            }
                            SettingsAction::SongOffsetMinus => {
                                s.adjust_song_offset(&track_key, -OFFSET_STEP_MS);
                            }
                            SettingsAction::SongOffsetPlus => {
                                s.adjust_song_offset(&track_key, OFFSET_STEP_MS);
                            }
                            SettingsAction::SongOffsetReset => {
                                s.song_offsets.remove(&track_key);
                            }
                            SettingsAction::SetLyricsSource(src) => {
                                if !track_key.is_empty() {
                                    match src {
                                        Some(chosen) => {
                                            s.lyrics_choices.insert(track_key, chosen);
                                        }
                                        None => {
                                            s.lyrics_choices.remove(&track_key);
                                        }
                                    }
                                }
                            }
                            SettingsAction::SetSourceSpotify => {
                                s.media_source = MediaSource::SpotifyOnly;
                            }
                            SettingsAction::SetSourceAny => {
                                s.media_source = MediaSource::AnyPlayer;
                            }
                            _ => {}
                        }
                        Arc::clone(&g.settings)
                    };

                    if let Some(mode) = startup_change {
                        (win.callbacks.apply_startup)(mode);
                    }
                    (win.callbacks.save_settings)(&saved_copy);
                    return Outcome::Repaint(win.island_hwnd, false);
                }

                if win.open_dropdown.is_some() {
                    win.open_dropdown = None;
                    return Outcome::Repaint(win.island_hwnd, false);
                }

                let pad = 8.0 * win.scale;
                if let Some(sl) = win.sliders.iter().find(|sl| sl.contains(x, y, pad)).copied() {
                    win.dragging_slider = Some(sl);
                    win.hovered_slider = Some(sl.kind);
                    let val = slider_value_from_x(x, sl.track_left, sl.track_right, sl.min, sl.max);
                    win.apply_slider_value(sl.kind, val);
                    return Outcome::StartSlider(win.island_hwnd);
                }

                Outcome::None
            });

            match outcome {
                Outcome::StartSlider(island) => {
                    SetCapture(hwnd);
                    let _ = PostMessageW(island, WM_APP_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
                    let _ = InvalidateRect(hwnd, None, false);
                }
                Outcome::ToggleMaximize => {
                    if IsZoomed(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
                Outcome::Close => {
                    let _ = DestroyWindow(hwnd);
                }
                Outcome::QuitApp(island) => {
                    let _ = DestroyWindow(hwnd);
                    let _ = PostMessageW(island, WM_DESTROY, WPARAM(0), LPARAM(0));
                }
                Outcome::Repaint(island, toggle_ct) => {
                    if toggle_ct {
                        let _ = PostMessageW(island, WM_APP_TOGGLE_CLICK_THROUGH, WPARAM(0), LPARAM(0));
                    } else {
                        let _ = PostMessageW(island, WM_APP_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
                Outcome::None => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_SETTINGS_TOOLTIP);
            SETTINGS_WIN.with(|c| {
                *c.borrow_mut() = None;
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_maps_track_positions_and_clamps() {
        assert_eq!(slider_value_from_x(100.0, 100.0, 300.0, 50, 250), 50);
        assert_eq!(slider_value_from_x(200.0, 100.0, 300.0, 50, 250), 150);
        assert_eq!(slider_value_from_x(300.0, 100.0, 300.0, 50, 250), 250);
        assert_eq!(slider_value_from_x(0.0, 100.0, 300.0, 0, 100), 0);
        assert_eq!(slider_value_from_x(500.0, 100.0, 300.0, 8, 48), 48);
    }
}
