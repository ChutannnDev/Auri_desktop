use crate::domain::{
    AccentMode, AppSettings, BgEffect, ExpandTrigger, HorizontalAlign, KaraokeEffect,
    LyricsSource, MediaSource, PillStyle, PlayerLayout, RomajiMode, ACCENT_PRESETS, FONT_MAX_PX,
    FONT_MIN_PX, OFFSET_STEP_MS, OPACITY_MAX_PCT, OPACITY_MIN_PCT, OPACITY_STEP_PCT, SCALE_MAX_PCT,
    SCALE_MIN_PCT, SCALE_STEP_PCT,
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
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, PostMessageW, RegisterClassW,
    SendMessageW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, HTCAPTION, HWND_TOPMOST,
    IDC_ARROW, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOW, WM_DESTROY, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_PAINT, WNDCLASSW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_APP_SETTINGS_CHANGED: u32 = 0x8002;
pub const WM_APP_TOGGLE_CLICK_THROUGH: u32 = 0x8003;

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
enum SettingsAction {
    Close,
    QuitApp,
    SelectTab(SettingsTab),
    ToggleDropdown(DropdownId),
    ToggleStartup,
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
    pub apply_startup: Box<dyn Fn(bool)>,
}

struct SettingsWinController {
    hwnd: HWND,
    island_hwnd: HWND,
    shared: Arc<Mutex<SettingsSharedState>>,
    callbacks: SettingsCallbacks,
    tab: SettingsTab,
    open_dropdown: Option<DropdownId>,
    hovered: Option<SettingsAction>,
    hits: Vec<SettingsHit>,
    scale: f32,
    _d2d: ID2D1Factory,
    _dw: IDWriteFactory,
    dc_rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    fmt_title: IDWriteTextFormat,
    fmt_nav: IDWriteTextFormat,
    fmt_label: IDWriteTextFormat,
    fmt_val: IDWriteTextFormat,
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
    let w_px = (500.0 * s).round() as i32;
    let h_px = (470.0 * s).round() as i32;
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
            WS_POPUP,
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
                hits: Vec::new(),
                scale: s,
                _d2d: d2d,
                _dw: dw,
                dc_rt,
                brush,
                fmt_title,
                fmt_nav,
                fmt_label,
                fmt_val,
                fmt_hint,
            });
        });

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

    fn paint(&mut self, hdc: windows::Win32::Graphics::Gdi::HDC, w: i32, h: i32) {
        let s = self.scale;
        self.hits.clear();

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

            // Header bar (height 44*s)
            self.draw_text(
                "Auri Settings",
                &self.fmt_title,
                D2D_RECT_F {
                    left: 18.0 * s,
                    top: 8.0 * s,
                    right: wf - 50.0 * s,
                    bottom: 38.0 * s,
                },
                rgba(1.0, 1.0, 1.0, 0.96),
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
            let cr = wf - 18.0 * s;
            let mut y = 58.0 * s;
            let row_h = 44.0 * s;
            let mut open_anchor: Option<(DropdownId, D2D_RECT_F)> = None;

            match self.tab {
                SettingsTab::Behavior => {
                    self.draw_row_label(cl, y, cr - 90.0 * s, "Start with Windows");
                    self.draw_pill_btn(
                        D2D_RECT_F {
                            left: cr - 72.0 * s,
                            top: y + 4.0 * s,
                            right: cr,
                            bottom: y + 30.0 * s,
                        },
                        if settings.start_with_windows { "On" } else { "Off" },
                        SettingsAction::ToggleStartup,
                        settings.start_with_windows,
                        accent,
                    );
                    y += row_h;

                    self.draw_row_label(cl, y, cr - 120.0 * s, "Expand trigger");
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

                    self.draw_row_label(cl, y, cr - 90.0 * s, "Hide when nothing plays");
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

                    self.draw_row_label(cl, y, cr - 110.0 * s, "Click-through (Ctrl+Alt+L)");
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
                    self.draw_row_label(cl, y, cr - 150.0 * s, "Monitor");
                    self.draw_stepper(
                        cr,
                        y,
                        &format!("{} / {} ({}%)", mon_idx_clamped + 1, mon_count, (mon.dpi_scale * 100.0).round() as i32),
                        SettingsAction::PrevMonitor,
                        SettingsAction::NextMonitor,
                        accent,
                    );
                    y += a_row_h;

                    self.draw_row_label(cl, y, cr - 140.0 * s, "Position");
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

                    self.draw_row_label(cl, y, cr - 150.0 * s, "Island size");
                    self.draw_stepper(
                        cr,
                        y,
                        &format!("{}%", settings.island_scale_pct),
                        SettingsAction::ScaleMinus,
                        SettingsAction::ScalePlus,
                        accent,
                    );
                    y += a_row_h;

                    self.draw_row_label(cl, y, cr - 150.0 * s, "Opacity");
                    self.draw_stepper(
                        cr,
                        y,
                        &format!("{}%", settings.opacity_pct),
                        SettingsAction::OpacityMinus,
                        SettingsAction::OpacityPlus,
                        accent,
                    );
                    y += a_row_h;

                    self.draw_row_label(cl, y, cr - 140.0 * s, "Background style");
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

                    self.draw_row_label(cl, y, cr - 140.0 * s, "Player layout");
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

                    self.draw_row_label(cl, y, cr - 140.0 * s, "Closed pill");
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

                    self.draw_row_label(cl, y, cr - 100.0 * s, "Accent color");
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
                    self.draw_row_label(cl, y, cr - 130.0 * s, "Romanization");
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

                    self.draw_row_label(cl, y, cr - 130.0 * s, "Karaoke effect");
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

                    self.draw_row_label(cl, y, cr - 150.0 * s, "Font size");
                    self.draw_stepper(
                        cr,
                        y,
                        &format!("{}px", settings.lyrics_font_px),
                        SettingsAction::FontMinus,
                        SettingsAction::FontPlus,
                        accent,
                    );
                    y += row_h;

                    self.draw_row_label(cl, y, cr - 180.0 * s, "Global offset");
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
                    self.draw_row_label(cl, y, cr - 180.0 * s, &song_lbl);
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
                    self.draw_row_label(cl, y, cr - 150.0 * s, "Lyrics source");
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
                    self.draw_row_label(cl, y, cr - 110.0 * s, "Spotify only");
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

                    self.draw_row_label(cl, y, cr - 110.0 * s, "Any media player");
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
                    DropdownId::PillStyle => [PillStyle::Lyrics, PillStyle::MinimalArt]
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
                        KaraokeEffect::Sweep,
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

            let _ = self.dc_rt.EndDraw(None, None);
        }
    }

    fn draw_row_label(&self, left: f32, top: f32, right: f32, label: &str) {
        self.draw_text(
            label,
            &self.fmt_label,
            D2D_RECT_F {
                left,
                top: top + 2.0 * self.scale,
                right,
                bottom: top + 32.0 * self.scale,
            },
            rgba(1.0, 1.0, 1.0, 0.88),
        );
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
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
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
            SETTINGS_WIN.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    let next = win.hits.iter().rev().find(|h| h.contains(x, y)).map(|h| h.action);
                    if next != win.hovered {
                        win.hovered = next;
                        changed = true;
                    }
                }
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;

            enum Outcome {
                None,
                Drag,
                Close,
                QuitApp(HWND),
                Repaint(HWND, bool),
            }

            let outcome = SETTINGS_WIN.with(|c| {
                let mut b = c.borrow_mut();
                let Some(win) = b.as_mut() else {
                    return Outcome::None;
                };
                if let Some(hit) = win.hits.iter().rev().find(|h| h.contains(x, y)) {
                    let act = hit.action;
                    if act == SettingsAction::Close {
                        return Outcome::Close;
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
                    let mut startup_change: Option<bool> = None;
                    let saved_copy = {
                        let mut g = win.shared.lock().unwrap();
                        let track_key = g.current_track_key.clone();
                        let s = Arc::make_mut(&mut g.settings);
                        match act {
                            SettingsAction::ToggleStartup => {
                                s.start_with_windows = !s.start_with_windows;
                                startup_change = Some(s.start_with_windows);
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

                    if let Some(enabled) = startup_change {
                        (win.callbacks.apply_startup)(enabled);
                    }
                    (win.callbacks.save_settings)(&saved_copy);
                    return Outcome::Repaint(win.island_hwnd, false);
                }

                if win.open_dropdown.is_some() {
                    win.open_dropdown = None;
                    return Outcome::Repaint(win.island_hwnd, false);
                }

                if y <= 44.0 * win.scale {
                    return Outcome::Drag;
                }
                Outcome::None
            });

            match outcome {
                Outcome::Close => {
                    let _ = DestroyWindow(hwnd);
                }
                Outcome::QuitApp(island) => {
                    let _ = DestroyWindow(hwnd);
                    let _ = PostMessageW(island, WM_DESTROY, WPARAM(0), LPARAM(0));
                }
                Outcome::Drag => {
                    let _ = ReleaseCapture();
                    let pt = POINT {
                        x: x as i32,
                        y: y as i32,
                    };
                    let lpar = ((pt.y & 0xFFFF) << 16) | (pt.x & 0xFFFF);
                    let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(lpar as isize));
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
            SETTINGS_WIN.with(|c| {
                *c.borrow_mut() = None;
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
