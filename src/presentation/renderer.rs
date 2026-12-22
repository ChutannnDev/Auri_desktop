use crate::domain::lrc::{
    find_active_line_index, format_time, interlude_line,
    karaoke_progress,
};
use crate::domain::{
    AccentMode, AppSettings, BgEffect, KaraokeEffect, LyricLine, LyricWord, MediaState, PillStyle,
    PlayerLayout, RomajiMode, TrackLyrics,
};
use windows::core::PCWSTR;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Geometry, ID2D1Layer,
    ID2D1PathGeometry, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    Prev,
    TogglePlay,
    Next,
    SeekBar,
    CycleRomaji,
    TogglePin,
    OpenSettings,
    Close,
}

#[derive(Debug, Clone, Copy)]
pub struct HitRegion {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub action: UiAction,
}

impl HitRegion {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

pub struct RenderSnapshot<'a> {
    pub media: Option<&'a MediaState>,
    pub lyrics: &'a TrackLyrics,
    pub loading_lyrics: bool,
    pub display_ms: i64,
    pub settings: &'a AppSettings,
    pub is_expanded: bool,
    pub morph_t: f32,
    pub cur_w_px: i32,
    pub cur_h_px: i32,
    pub cur_radius_px: f32,
    pub scale: f32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub lyric_slide_px: f32,
    pub hovered_action: Option<UiAction>,
    pub show_tooltip: bool,
    pub seeking: bool,
    pub anim_time_sec: f32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn make_text_format(
    dw: &IDWriteFactory,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
    wrap: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    make_text_format_with_font(dw, "Segoe UI", size, weight, align, valign, wrap)
}

fn make_lyrics_text_format(
    dw: &IDWriteFactory,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
    wrap: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    make_text_format_with_font(dw, "Candara", size, weight, align, valign, wrap)
}

fn make_text_format_with_font(
    dw: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
    wrap: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    unsafe {
        let font = wide(family);
        let locale = wide("en-US");
        let fmt = dw.CreateTextFormat(
            PCWSTR(font.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(locale.as_ptr()),
        )?;
        fmt.SetTextAlignment(align)?;
        fmt.SetParagraphAlignment(valign)?;
        fmt.SetWordWrapping(if wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        })?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        let _ = fmt.SetTrimming(&trimming, None);
        Ok(fmt)
    }
}

/// Smallest share of its normal size a long lyric is shrunk to.
const MIN_FIT_SCALE: f32 = 0.55;

/// A lyric must be readable in full, so shrink it until nothing is wrapped out of or trimmed
/// off its box.
fn fit_layout(
    layout: &IDWriteTextLayout,
    fmt: &IDWriteTextFormat,
    utf16_len: u32,
    max_w: f32,
    max_h: f32,
) {
    unsafe {
        let base = fmt.GetFontSize();
        let range = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: utf16_len,
        };
        let mut size = base;
        while size > base * MIN_FIT_SCALE {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let mut lines = [DWRITE_LINE_METRICS::default(); 8];
            let mut count = 0u32;
            // `GetLineMetrics` fails when there are more lines than `lines`: too tall anyway.
            let fits = layout.GetMetrics(&mut metrics).is_ok()
                && metrics.width <= max_w + 0.5
                && metrics.height <= max_h + 0.5
                && layout.GetLineMetrics(Some(&mut lines), &mut count).is_ok()
                && lines.iter().take(count as usize).all(|l| !l.isTrimmed.as_bool());
            if fits {
                break;
            }
            size = (size * 0.94).max(base * MIN_FIT_SCALE);
            let _ = layout.SetFontSize(size, range);
        }
    }
}

/// `(text, box width, box height, font size)` a cached layout was built for.
type LayoutKey = (String, i32, i32, u32);

pub struct IslandRenderer {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    dc_rt: ID2D1DCRenderTarget,
    solid_brush: ID2D1SolidColorBrush,
    layer: ID2D1Layer,
    cached_scale: f32,
    cached_font_px: u32,
    fmt_idle: IDWriteTextFormat,
    fmt_tooltip: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_artist: IDWriteTextFormat,
    fmt_pill_lyric: IDWriteTextFormat,
    fmt_pill_romaji: IDWriteTextFormat,
    fmt_pill_next: IDWriteTextFormat,
    fmt_karaoke_pill_lyric: IDWriteTextFormat,
    fmt_karaoke_pill_romaji: IDWriteTextFormat,
    fmt_karaoke_pill_next: IDWriteTextFormat,
    fmt_card_active: IDWriteTextFormat,
    fmt_card_dim: IDWriteTextFormat,
    fmt_card_romaji: IDWriteTextFormat,
    fmt_time_left: IDWriteTextFormat,
    fmt_time_right: IDWriteTextFormat,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    cap_w: i32,
    cap_h: i32,
    cached_art_ptr: usize,
    cached_art_bmp: Option<ID2D1Bitmap>,
    cached_bg_bmp: Option<ID2D1Bitmap>,
    cached_karaoke_key: LayoutKey,
    cached_karaoke_layout: Option<IDWriteTextLayout>,
    cached_romaji_key: LayoutKey,
    cached_romaji_layout: Option<IDWriteTextLayout>,
    cached_backing_key: LayoutKey,
    cached_backing_layout: Option<IDWriteTextLayout>,
    cached_fitted: Vec<(LayoutKey, IDWriteTextLayout)>,
    cached_notch_key: (i32, i32, i32, i32, i32),
    cached_notch_geo: Option<ID2D1PathGeometry>,
}

impl IslandRenderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            // Direct2D renders into a CPU GDI DIB for UpdateLayeredWindow; software rasterization
            // writes straight to RAM without loading a 50+ MB GPU driver / D3D11 heap or reading back.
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
            let dc_rt = d2d_factory.CreateDCRenderTarget(&rt_props)?;
            let solid_brush = dc_rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)?;
            let layer = dc_rt.CreateLayer(None)?;

            let s = 1.0f32;
            let font_px = 16u32;
            let fmt_idle = make_text_format(
                &dwrite_factory,
                12.0 * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_tooltip = make_text_format(
                &dwrite_factory,
                9.5 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_title = make_text_format(
                &dwrite_factory,
                15.0 * s,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_artist = make_text_format(
                &dwrite_factory,
                12.0 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_pill_lyric = make_lyrics_text_format(
                &dwrite_factory,
                13.0 * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_pill_romaji = make_lyrics_text_format(
                &dwrite_factory,
                10.5 * s,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_pill_next = make_lyrics_text_format(
                &dwrite_factory,
                9.0 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_karaoke_pill_lyric = make_lyrics_text_format(
                &dwrite_factory,
                18.0 * s,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_karaoke_pill_romaji = make_lyrics_text_format(
                &dwrite_factory,
                13.5 * s,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_karaoke_pill_next = make_lyrics_text_format(
                &dwrite_factory,
                11.0 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_card_active = make_lyrics_text_format(
                &dwrite_factory,
                font_px as f32 * s,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            let fmt_card_dim = make_lyrics_text_format(
                &dwrite_factory,
                (font_px as f32 - 2.0) * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            let fmt_card_romaji = make_lyrics_text_format(
                &dwrite_factory,
                (font_px as f32 - 4.0).max(10.5) * s,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            let fmt_time_left = make_text_format(
                &dwrite_factory,
                11.5 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let fmt_time_right = make_text_format(
                &dwrite_factory,
                11.5 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;

            let mut renderer = Self {
                d2d_factory,
                dwrite_factory,
                dc_rt,
                solid_brush,
                layer,
                cached_scale: s,
                cached_font_px: font_px,
                fmt_idle,
                fmt_tooltip,
                fmt_title,
                fmt_artist,
                fmt_pill_lyric,
                fmt_pill_romaji,
                fmt_pill_next,
                fmt_karaoke_pill_lyric,
                fmt_karaoke_pill_romaji,
                fmt_karaoke_pill_next,
                fmt_card_active,
                fmt_card_dim,
                fmt_card_romaji,
                fmt_time_left,
                fmt_time_right,
                mem_dc: HDC::default(),
                bitmap: HBITMAP::default(),
                old_obj: HGDIOBJ::default(),
                cap_w: 0,
                cap_h: 0,
                cached_art_ptr: 0,
                cached_art_bmp: None,
                cached_bg_bmp: None,
                cached_karaoke_key: Default::default(),
                cached_karaoke_layout: None,
                cached_romaji_key: Default::default(),
                cached_romaji_layout: None,
                cached_backing_key: Default::default(),
                cached_backing_layout: None,
                cached_fitted: Vec::with_capacity(8),
                cached_notch_key: (0, 0, 0, 0, 0),
                cached_notch_geo: None,
            };

            // Warm up DIB surface (max expanded bounds at 1.3x) and Direct2D shader pipeline
            renderer.ensure_surface_capacity(820, 260);
            renderer.warm_up_pipeline();
            Ok(renderer)
        }
    }

    fn warm_up_pipeline(&mut self) {
        if self.mem_dc.is_invalid() {
            return;
        }
        unsafe {
            let rc = RECT {
                left: 0,
                top: 0,
                right: 64,
                bottom: 32,
            };
            if self.dc_rt.BindDC(self.mem_dc, &rc).is_ok() {
                self.dc_rt.BeginDraw();
                self.dc_rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
                // Warm DirectWrite's CJK + symbol fallback fonts before the window is shown.
                let box_rc = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: 64.0,
                    bottom: 32.0,
                };
                self.draw_plain_text("A あ 가 漢 ♪", &self.fmt_pill_lyric, box_rc, rgba(1.0, 1.0, 1.0, 0.01));
                self.draw_plain_text("A あ 가 漢 ♪", &self.fmt_card_active, box_rc, rgba(1.0, 1.0, 1.0, 0.01));
                self.dc_rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
                let _ = self.dc_rt.EndDraw(None, None);
            }
        }
    }

    fn sync_formats(&mut self, scale: f32, font_px: u32) {
        if (self.cached_scale - scale).abs() < 0.01 && self.cached_font_px == font_px {
            return;
        }
        self.cached_scale = scale;
        self.cached_font_px = font_px;
        self.cached_karaoke_layout = None;
        self.cached_romaji_layout = None;
        self.cached_backing_layout = None;
        self.cached_fitted.clear();

        if let Ok(f) = make_text_format(
            &self.dwrite_factory,
            12.0 * scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_idle = f;
        }
        if let Ok(f) = make_text_format(
            &self.dwrite_factory,
            9.5 * scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_tooltip = f;
        }
        if let Ok(f) = make_text_format(
            &self.dwrite_factory,
            15.0 * scale,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_title = f;
        }
        if let Ok(f) = make_text_format(
            &self.dwrite_factory,
            12.0 * scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_artist = f;
        }
        let pill_lyric_px = (font_px as f32 * (13.0 / 16.0)).clamp(7.0, 26.0);
        let pill_romaji_px = (font_px as f32 * (10.5 / 16.0)).clamp(6.0, 20.0);
        let pill_next_px = (font_px as f32 * (9.0 / 16.0)).clamp(5.5, 14.5);
        let karaoke_pill_lyric_px = (font_px as f32 * 1.0).clamp(9.0, 32.0);
        let karaoke_pill_romaji_px = (font_px as f32 * 0.74).clamp(7.5, 24.0);
        let karaoke_pill_next_px = (font_px as f32 * 0.62).clamp(7.0, 18.0);
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            pill_lyric_px * scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_pill_lyric = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            pill_romaji_px * scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_pill_romaji = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            pill_next_px * scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_pill_next = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            karaoke_pill_lyric_px * scale,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_karaoke_pill_lyric = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            karaoke_pill_romaji_px * scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_karaoke_pill_romaji = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            karaoke_pill_next_px * scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_karaoke_pill_next = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            font_px as f32 * scale,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        ) {
            self.fmt_card_active = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            (font_px as f32 - 2.0).max(6.0) * scale,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        ) {
            self.fmt_card_dim = f;
        }
        if let Ok(f) = make_lyrics_text_format(
            &self.dwrite_factory,
            (font_px as f32 - 4.0).clamp(6.0, (font_px as f32 * 0.85).max(6.0)) * scale,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
        ) {
            self.fmt_card_romaji = f;
        }
        if let Ok(f) = make_text_format(
            &self.dwrite_factory,
            11.5 * scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_time_left = f;
        }
        if let Ok(f) = make_text_format(
            &self.dwrite_factory,
            11.5 * scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        ) {
            self.fmt_time_right = f;
        }
    }

    fn ensure_surface_capacity(&mut self, need_w: i32, need_h: i32) {
        if need_w <= self.cap_w && need_h <= self.cap_h && !self.mem_dc.is_invalid() {
            return;
        }
        let alloc_w = need_w.max(self.cap_w).max(64);
        let alloc_h = need_h.max(self.cap_h).max(64);
        unsafe {
            self.release_surface();
            let dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: alloc_w,
                    biHeight: -alloc_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            if let Ok(hbmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                let old = SelectObject(dc, hbmp);
                self.mem_dc = dc;
                self.bitmap = hbmp;
                self.old_obj = old;
                self.cap_w = alloc_w;
                self.cap_h = alloc_h;
            } else {
                let _ = DeleteDC(dc);
            }
        }
    }

    fn release_surface(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(self.bitmap);
                }
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
                self.bitmap = HBITMAP::default();
                self.old_obj = HGDIOBJ::default();
                self.cap_w = 0;
                self.cap_h = 0;
            }
        }
    }

    #[inline]
    fn set_brush(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe {
            self.solid_brush.SetColor(&c);
        }
        &self.solid_brush
    }

    fn sync_album_art_bitmap(&mut self, media: Option<&MediaState>) {
        let Some(m) = media else {
            self.cached_art_ptr = 0;
            self.cached_art_bmp = None;
            self.cached_bg_bmp = None;
            return;
        };
        let art_ptr = m
            .album_art
            .as_ref()
            .map(|a| std::sync::Arc::as_ptr(a) as usize)
            .unwrap_or(0);
        if self.cached_art_ptr == art_ptr && self.cached_art_bmp.is_some() == (art_ptr != 0) {
            return;
        }
        self.cached_art_ptr = art_ptr;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        self.cached_art_bmp = m.album_art.as_ref().and_then(|art| unsafe {
            self.dc_rt
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: art.width,
                        height: art.height,
                    },
                    Some(art.bgra_premul.as_ptr() as *const std::ffi::c_void),
                    art.width * 4,
                    &props,
                )
                .ok()
        });
        self.cached_bg_bmp = m.album_art.as_ref().and_then(|art| {
            if art.bg_blur_bgra.is_empty() {
                return None;
            }
            unsafe {
                self.dc_rt
                    .CreateBitmap(
                        D2D_SIZE_U {
                            width: art.bg_blur_w,
                            height: art.bg_blur_h,
                        },
                        Some(art.bg_blur_bgra.as_ptr() as *const std::ffi::c_void),
                        art.bg_blur_w * 4,
                        &props,
                    )
                    .ok()
            }
        });
    }

    fn get_or_build_layout(
        dw: &IDWriteFactory,
        cache_key: &mut LayoutKey,
        cache_slot: &mut Option<IDWriteTextLayout>,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
        font_key: u32,
    ) -> Option<IDWriteTextLayout> {
        let w_key = max_w.round() as i32;
        let h_key = max_h.round() as i32;
        if cache_slot.is_some()
            && cache_key.0 == text
            && cache_key.1 == w_key
            && cache_key.2 == h_key
            && cache_key.3 == font_key
        {
            return cache_slot.clone();
        }
        let wtext: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe { dw.CreateTextLayout(&wtext, fmt, max_w.max(1.0), max_h.max(1.0)) }.ok()?;
        fit_layout(&layout, fmt, wtext.len() as u32, max_w, max_h);
        *cache_key = (text.to_string(), w_key, h_key, font_key);
        *cache_slot = Some(layout.clone());
        Some(layout)
    }

    fn draw_karaoke_layout(
        &self,
        layout: &IDWriteTextLayout,
        words: &[LyricWord],
        effective_ms: i64,
        rect: D2D_RECT_F,
        lit_color: D2D1_COLOR_F,
        dim_color: D2D1_COLOR_F,
        effect: KaraokeEffect,
        scale: f32,
        anim_time_sec: f32,
        enter_alpha: f32,
    ) {
        unsafe {
            let enter = enter_alpha.clamp(0.0, 1.0);
            let lit_color = rgba(lit_color.r, lit_color.g, lit_color.b, lit_color.a * enter);
            let dim_color = rgba(dim_color.r, dim_color.g, dim_color.b, dim_color.a * enter);

            let origin = D2D_POINT_2F {
                x: rect.left,
                y: rect.top,
            };

            let draw_halo = |this: &Self, pt: D2D_POINT_2F, glow_alpha: f32| {
                let a = glow_alpha * enter;
                if a <= 0.01 {
                    return;
                }
                let d = 1.1 * scale;
                let inner_col = rgba(lit_color.r, lit_color.g, lit_color.b, a);
                for (dx, dy) in [(-d, 0.0), (d, 0.0), (0.0, -d), (0.0, d)] {
                    this.dc_rt.DrawTextLayout(
                        D2D_POINT_2F {
                            x: pt.x + dx,
                            y: pt.y + dy,
                        },
                        layout,
                        this.set_brush(inner_col),
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            };

            let _ = anim_time_sec;
            let line_frac = match (words.first(), words.last()) {
                (Some(first), Some(last)) if last.end_ms > first.start_ms => {
                    ((effective_ms - first.start_ms) as f32
                        / (last.end_ms - first.start_ms) as f32)
                        .clamp(0.0, 1.0)
                }
                _ => 1.0,
            };

            // Line-level effects (or lines without timed words): light the whole line.
            if matches!(effect, KaraokeEffect::Fade | KaraokeEffect::LineFocus) || words.is_empty()
            {
                if effect == KaraokeEffect::LineFocus {
                    // Clean whole-line highlight with a sleek bottom underline progress bar.
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut metrics).is_ok() && metrics.width > 2.0 {
                        let bx0 = (rect.left + metrics.left).max(rect.left);
                        let bx1 = (rect.left + metrics.left + metrics.width).min(rect.right);
                        let by = (rect.top + metrics.top + metrics.height + 1.0 * scale)
                            .min(rect.bottom - 1.8 * scale);
                        let bar_r = bx0 + (bx1 - bx0) * line_frac;
                        if bar_r > bx0 + 1.5 {
                            let bar = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: bx0,
                                    top: by,
                                    right: bar_r,
                                    bottom: by + 1.8 * scale,
                                },
                                radiusX: 0.9 * scale,
                                radiusY: 0.9 * scale,
                            };
                            self.dc_rt.FillRoundedRectangle(
                                &bar,
                                self.set_brush(rgba(
                                    lit_color.r,
                                    lit_color.g,
                                    lit_color.b,
                                    0.72 * enter,
                                )),
                            );
                        }
                    }
                }
                self.dc_rt.DrawTextLayout(
                    origin,
                    layout,
                    self.set_brush(lit_color),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                return;
            }

            self.dc_rt.DrawTextLayout(
                origin,
                layout,
                self.set_brush(dim_color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );

            let has_word_glow = matches!(
                effect,
                KaraokeEffect::Glow | KaraokeEffect::Bounce | KaraokeEffect::Highlight
            );
            let draw_lit = |this: &Self, pt: D2D_POINT_2F, glow_alpha: f32, lift_px: f32| {
                let draw_pt = D2D_POINT_2F {
                    x: pt.x,
                    y: pt.y - lift_px,
                };
                if has_word_glow {
                    draw_halo(this, draw_pt, glow_alpha);
                }
                this.dc_rt.DrawTextLayout(
                    draw_pt,
                    layout,
                    this.set_brush(lit_color),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            };

            if let Some((u16_start, u16_len, raw_frac)) = karaoke_progress(words, effective_ms) {
                let frac = raw_frac.clamp(0.0, 1.0);
                // Linear fill: the lit edge sits exactly where the singer is, never ahead or behind
                let eased = frac;
                // Emphasis: notes held 1s..2s ramp up to a stronger glow (and lift in Bounce mode).
                let held_ms = words
                    .iter()
                    .find(|w| w.utf16_start == u16_start)
                    .map_or(0, |w| w.end_ms - w.start_ms);
                let emphasis = ((held_ms - 1000) as f32 / 1000.0).clamp(0.0, 1.0);
                // Only Bounce lifts the active word; Glow stays completely steady.
                let word_lift = if effect == KaraokeEffect::Bounce {
                    (2.2 + 1.4 * emphasis) * scale * (frac * std::f32::consts::PI).sin()
                } else {
                    0.0
                };

                let mut x0 = 0.0f32;
                let mut y0 = 0.0f32;
                let mut m0 = DWRITE_HIT_TEST_METRICS::default();
                let mut x1 = 0.0f32;
                let mut y1 = 0.0f32;
                let mut m1 = DWRITE_HIT_TEST_METRICS::default();

                let end_pos = u16_start.saturating_add(u16_len);
                let ok0 = layout
                    .HitTestTextPosition(u16_start, false, &mut x0, &mut y0, &mut m0)
                    .is_ok();
                // Trailing edge of the word's last character: asking for the position after it
                // lands on the next visual line when the text wraps, which made the sweep jump.
                let ok1 = layout
                    .HitTestTextPosition(
                        end_pos.saturating_sub(1).max(u16_start),
                        u16_len > 0,
                        &mut x1,
                        &mut y1,
                        &mut m1,
                    )
                    .is_ok();

                if ok0 && ok1 {
                    let clip_bottom = rect.bottom;
                    if m0.top > 1.0 {
                        let upper_clip = D2D_RECT_F {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: (rect.top + m0.top).min(clip_bottom),
                        };
                        self.dc_rt
                            .PushAxisAlignedClip(&upper_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        draw_lit(self, origin, 0.08, 0.0);
                        self.dc_rt.PopAxisAlignedClip();
                    }

                    let word_left = (rect.left + x0).clamp(rect.left, rect.right);
                    let word_right = if (m1.top - m0.top).abs() < 2.0 {
                        (rect.left + x1).clamp(word_left, rect.right)
                    } else {
                        (rect.left + x0 + m0.width).clamp(word_left, rect.right)
                    };
                    let line_right = word_left + (word_right - word_left) * eased;

                    // Already-sung words on the current line
                    if word_left > rect.left + 0.5 {
                        let prefix_clip = D2D_RECT_F {
                            left: rect.left,
                            top: (rect.top + m0.top - 2.0 * scale).max(rect.top - 2.0 * scale),
                            right: word_left,
                            bottom: (rect.top + m0.top + m0.height + 2.0).min(clip_bottom),
                        };
                        self.dc_rt
                            .PushAxisAlignedClip(&prefix_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        draw_lit(self, origin, 0.09, 0.0);
                        self.dc_rt.PopAxisAlignedClip();
                    }

                    // Currently singing word
                    let active_right = if effect == KaraokeEffect::Highlight {
                        word_right
                    } else {
                        line_right
                    };
                    if active_right > word_left {
                        let active_clip = D2D_RECT_F {
                            left: word_left,
                            top: (rect.top + m0.top - 4.0 * scale).max(rect.top - 4.0 * scale),
                            right: active_right.min(rect.right),
                            bottom: (rect.top + m0.top + m0.height + 2.0).min(clip_bottom),
                        };
                        self.dc_rt
                            .PushAxisAlignedClip(&active_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        let active_glow = if effect == KaraokeEffect::Highlight {
                            0.14
                        } else {
                            0.18 + 0.16 * emphasis
                        };
                        draw_lit(self, origin, active_glow, word_lift);
                        self.dc_rt.PopAxisAlignedClip();

                        // Highlight mode adds a clean animated underline bar under the active word.
                        if effect == KaraokeEffect::Highlight && line_right > word_left + 1.0 {
                            let bar_y = (rect.top + m0.top + m0.height - 1.0 * scale)
                                .min(clip_bottom - 2.0 * scale);
                            let bar = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: word_left,
                                    top: bar_y,
                                    right: line_right.min(rect.right),
                                    bottom: bar_y + 1.8 * scale,
                                },
                                radiusX: 0.9 * scale,
                                radiusY: 0.9 * scale,
                            };
                            self.dc_rt.FillRoundedRectangle(
                                &bar,
                                self.set_brush(rgba(
                                    lit_color.r,
                                    lit_color.g,
                                    lit_color.b,
                                    0.82 * enter,
                                )),
                            );
                        }
                    }
                }
            }
        }
    }

    /// Backing vocals: their own smaller, quieter row with their own sweep.
    fn draw_backing_vocal(
        &mut self,
        line: &LyricLine,
        effective_ms: i64,
        rect: D2D_RECT_F,
        fmt: &IDWriteTextFormat,
        settings: &AppSettings,
        s: f32,
        anim_time_sec: f32,
        enter_alpha: f32,
    ) {
        let (text, words) = match &line.romanized_text {
            Some(rom) if settings.romaji_mode == RomajiMode::Romaji => {
                (rom.as_str(), line.romanized_words.as_slice())
            }
            _ => (line.text.as_str(), line.words.as_slice()),
        };
        if let Some(layout) = Self::get_or_build_layout(
            &self.dwrite_factory,
            &mut self.cached_backing_key,
            &mut self.cached_backing_layout,
            text,
            fmt,
            rect.right - rect.left,
            rect.bottom - rect.top,
            settings.lyrics_font_px,
        ) {
            self.draw_karaoke_layout(
                &layout,
                words,
                effective_ms,
                rect,
                rgba(1.0, 1.0, 1.0, 0.72),
                rgba(1.0, 1.0, 1.0, 0.30),
                settings.karaoke_effect,
                s,
                anim_time_sec,
                enter_alpha,
            );
        }
    }

    fn draw_bg_effect(
        &self,
        bounds: D2D_RECT_F,
        clip_geo: &ID2D1Geometry,
        effect: BgEffect,
        accent: D2D1_COLOR_F,
        palette: [(f32, f32, f32); 4],
        opacity: f32,
        t: f32,
    ) {
        if effect == BgEffect::Solid {
            return;
        }
        unsafe {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: bounds,
                geometricMask: std::mem::ManuallyDrop::new(Some(clip_geo.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                ..Default::default()
            };
            self.dc_rt.PushLayer(&params, &self.layer);
            std::mem::ManuallyDrop::into_inner(params.geometricMask);

            let w = (bounds.right - bounds.left).max(1.0);
            let h = (bounds.bottom - bounds.top).max(1.0);

            match effect {
                BgEffect::Solid => {}
                BgEffect::Ambient => {
                    let stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(accent.r, accent.g, accent.b, 0.0),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 0.52,
                            color: rgba(accent.r, accent.g, accent.b, 0.08 * opacity),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(accent.r, accent.g, accent.b, 0.44 * opacity),
                        },
                    ];
                    if let Ok(stop_col) = self.dc_rt.CreateGradientStopCollection(
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    ) {
                        let lprops = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: D2D_POINT_2F {
                                x: bounds.left,
                                y: bounds.top,
                            },
                            endPoint: D2D_POINT_2F {
                                x: bounds.left,
                                y: bounds.bottom,
                            },
                        };
                        if let Ok(grad) =
                            self.dc_rt.CreateLinearGradientBrush(&lprops, None, &stop_col)
                        {
                            self.dc_rt.FillRectangle(&bounds, &grad);
                        }
                    }
                }
                BgEffect::Animated => {
                    let cx = (bounds.left + bounds.right) * 0.5;
                    let cy = (bounds.top + bounds.bottom) * 0.5;
                    let diag = w.hypot(h);

                    // Counter-rotating blurred album-art mesh (or tinted base)
                    if let Some(bg_bmp) = &self.cached_bg_bmp {
                        let rot_around = |angle: f32, cx: f32, cy: f32| -> Matrix3x2 {
                            let (sin_a, cos_a) = angle.sin_cos();
                            Matrix3x2 {
                                M11: cos_a,
                                M12: sin_a,
                                M21: -sin_a,
                                M22: cos_a,
                                M31: cx - cx * cos_a + cy * sin_a,
                                M32: cy - cx * sin_a - cy * cos_a,
                            }
                        };

                        let breath = 1.0 + 0.09 * (t * 0.62).sin();
                        let layers = [
                            (
                                cx + w * 0.14 * (t * 0.55).sin(),
                                cy + h * 0.16 * (t * 0.44).cos(),
                                diag * 1.50 * breath,
                                t * 0.42,
                                1.0 * opacity,
                            ),
                            (
                                cx - w * 0.18 * (t * 0.48 + 1.2).cos(),
                                cy + h * 0.18 * (t * 0.39 + 0.6).sin(),
                                diag * 1.62 * (2.0 - breath),
                                -t * 0.34 + 2.1,
                                0.58 * opacity,
                            ),
                        ];

                        for (lx, ly, sz, angle, alpha) in layers {
                            let half = sz * 0.5;
                            let dst = D2D_RECT_F {
                                left: lx - half,
                                top: ly - half,
                                right: lx + half,
                                bottom: ly + half,
                            };
                            let mat = rot_around(angle, lx, ly);
                            self.dc_rt.SetTransform(&mat);
                            self.dc_rt.DrawBitmap(
                                bg_bmp,
                                Some(&dst),
                                alpha,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }
                        self.dc_rt.SetTransform(&Matrix3x2::identity());
                    } else {
                        let (br, bg, bb) = palette[2];
                        self.dc_rt.FillRectangle(
                            &bounds,
                            self.set_brush(rgba(br * 0.28, bg * 0.28, bb * 0.36, 0.96 * opacity)),
                        );
                    }

                    // Drifting aurora orbs
                    let (p0r, p0g, p0b) = palette[0];
                    let (p1r, p1g, p1b) = palette[1];
                    let orbs = [
                        (
                            cx + w * 0.38 * (t * 0.68).sin(),
                            cy + h * 0.30 * (t * 0.52).cos(),
                            w * (0.44 + 0.08 * (t * 0.90).sin()),
                            h * (0.85 + 0.12 * (t * 0.72).cos()),
                            accent.r,
                            accent.g,
                            accent.b,
                            0.52 * opacity,
                        ),
                        (
                            cx + w * 0.36 * (t * 0.54 + 2.2).cos(),
                            cy + h * 0.34 * (t * 0.70 + 1.0).sin(),
                            w * (0.40 + 0.07 * (t * 0.80 + 1.5).cos()),
                            h * (0.80 + 0.12 * (t * 0.64).sin()),
                            p1r,
                            p1g,
                            p1b,
                            0.46 * opacity,
                        ),
                        (
                            cx + w * 0.42 * (t * 0.86 + 4.1).sin(),
                            cy + h * 0.26 * (t * 1.12).sin(),
                            w * (0.34 + 0.06 * (t * 1.05).sin()),
                            h * (0.72 + 0.10 * (t * 0.88).cos()),
                            (p0r * 0.75 + 0.25).min(1.0),
                            (p0g * 0.75 + 0.25).min(1.0),
                            (p0b * 0.75 + 0.25).min(1.0),
                            0.38 * opacity,
                        ),
                    ];

                    for (ox, oy, rx, ry, cr, cg, cb, peak_a) in orbs {
                        let stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: rgba(cr, cg, cb, peak_a),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 0.48,
                                color: rgba(cr, cg, cb, peak_a * 0.34),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: rgba(cr, cg, cb, 0.0),
                            },
                        ];
                        if let Ok(stop_col) = self.dc_rt.CreateGradientStopCollection(
                            &stops,
                            D2D1_GAMMA_2_2,
                            D2D1_EXTEND_MODE_CLAMP,
                        ) {
                            let rprops = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                                center: D2D_POINT_2F { x: ox, y: oy },
                                gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                                radiusX: rx.max(24.0),
                                radiusY: ry.max(24.0),
                            };
                            if let Ok(grad) = self
                                .dc_rt
                                .CreateRadialGradientBrush(&rprops, None, &stop_col)
                            {
                                self.dc_rt.FillRectangle(&bounds, &grad);
                            }
                        }
                    }

                    // Diagonal silk shimmer sweep
                    let phase = (t * 0.24).fract();
                    let sweep_x = bounds.left - w * 0.35 + (w * 1.70) * phase;
                    let shimmer_stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: rgba(1.0, 1.0, 1.0, 0.0),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 0.5,
                            color: rgba(1.0, 1.0, 1.0, 0.14 * opacity),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: rgba(1.0, 1.0, 1.0, 0.0),
                        },
                    ];
                    if let Ok(stop_col) = self.dc_rt.CreateGradientStopCollection(
                        &shimmer_stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    ) {
                        let lprops = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: D2D_POINT_2F {
                                x: sweep_x - w * 0.22,
                                y: bounds.top,
                            },
                            endPoint: D2D_POINT_2F {
                                x: sweep_x + w * 0.22,
                                y: bounds.bottom,
                            },
                        };
                        if let Ok(grad) =
                            self.dc_rt.CreateLinearGradientBrush(&lprops, None, &stop_col)
                        {
                            self.dc_rt.FillRectangle(&bounds, &grad);
                        }
                    }

                    // Balanced dark scrim so white karaoke lyrics stay crisp & readable
                    self.dc_rt.FillRectangle(
                        &bounds,
                        self.set_brush(rgba(0.02, 0.02, 0.04, 0.18 * opacity)),
                    );
                }
            }

            self.dc_rt.PopLayer();
        }
    }

    fn draw_glowing_progress_bar(
        &self,
        left: f32,
        right: f32,
        cy: f32,
        h: f32,
        pct: f32,
        accent: D2D1_COLOR_F,
        s: f32,
        hovered: bool,
        hits: &mut Vec<HitRegion>,
    ) {
        let w = (right - left).max(1.0);
        let clamped_pct = pct.clamp(0.0, 1.0);
        let fill_w = (w * clamped_pct).max(h);
        let bar_h = if hovered { h * 1.25 } else { h };
        unsafe {
            self.dc_rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left,
                        top: cy - bar_h * 0.5,
                        right,
                        bottom: cy + bar_h * 0.5,
                    },
                    radiusX: bar_h * 0.5,
                    radiusY: bar_h * 0.5,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, if hovered { 0.24 } else { 0.16 })),
            );
            // Soft luminous halo behind filled bar
            self.dc_rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: left - 1.0 * s,
                        top: cy - bar_h * 0.5 - 2.0 * s,
                        right: left + fill_w + 1.0 * s,
                        bottom: cy + bar_h * 0.5 + 2.0 * s,
                    },
                    radiusX: bar_h,
                    radiusY: bar_h,
                },
                self.set_brush(rgba(
                    accent.r,
                    accent.g,
                    accent.b,
                    if hovered { 0.34 } else { 0.20 },
                )),
            );
            self.dc_rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left,
                        top: cy - bar_h * 0.5,
                        right: left + fill_w,
                        bottom: cy + bar_h * 0.5,
                    },
                    radiusX: bar_h * 0.5,
                    radiusY: bar_h * 0.5,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.96)),
            );
            let knob_x = (left + w * clamped_pct).clamp(left, right);
            let halo_r = if hovered { 9.5 * s } else { 7.0 * s };
            let halo_a = if hovered { 0.36 } else { 0.22 };
            self.dc_rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: knob_x, y: cy },
                    radiusX: halo_r,
                    radiusY: halo_r,
                },
                self.set_brush(rgba(accent.r, accent.g, accent.b, halo_a)),
            );
            let knob_r = if hovered { 6.0 * s } else { 4.8 * s };
            self.dc_rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: knob_x, y: cy },
                    radiusX: knob_r,
                    radiusY: knob_r,
                },
                self.set_brush(rgba(1.0, 1.0, 1.0, 0.98)),
            );
        }
        hits.push(HitRegion {
            left,
            top: cy - 12.0 * s,
            right,
            bottom: cy + 12.0 * s,
            action: UiAction::SeekBar,
        });
    }

    fn draw_compact_transport(
        &self,
        hits: &mut Vec<HitRegion>,
        center_x: f32,
        cy: f32,
        s: f32,
        is_playing: bool,
        hovered: Option<UiAction>,
        accent: D2D1_COLOR_F,
    ) {
        unsafe {
            let prev_cx = center_x - 42.0 * s;
            let prev_hov = hovered == Some(UiAction::Prev);
            self.draw_control_hover_bg(prev_cx, cy, 13.0 * s, prev_hov, false, accent);
            let prev_col = rgba(1.0, 1.0, 1.0, if prev_hov { 1.0 } else { 0.88 });
            self.draw_filled_triangle(
                D2D_POINT_2F { x: prev_cx - 6.5 * s, y: cy },
                D2D_POINT_2F { x: prev_cx - 0.5 * s, y: cy - 4.5 * s },
                D2D_POINT_2F { x: prev_cx - 0.5 * s, y: cy + 4.5 * s },
                prev_col,
            );
            self.draw_filled_triangle(
                D2D_POINT_2F { x: prev_cx - 0.5 * s, y: cy },
                D2D_POINT_2F { x: prev_cx + 5.5 * s, y: cy - 4.5 * s },
                D2D_POINT_2F { x: prev_cx + 5.5 * s, y: cy + 4.5 * s },
                prev_col,
            );
            hits.push(HitRegion {
                left: prev_cx - 14.0 * s,
                top: cy - 14.0 * s,
                right: prev_cx + 14.0 * s,
                bottom: cy + 14.0 * s,
                action: UiAction::Prev,
            });

            let play_hov = hovered == Some(UiAction::TogglePlay);
            self.draw_control_hover_bg(center_x, cy, 14.0 * s, play_hov, false, accent);
            let play_col = rgba(1.0, 1.0, 1.0, 0.98);
            if is_playing {
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: center_x - 4.5 * s,
                            top: cy - 6.0 * s,
                            right: center_x - 1.5 * s,
                            bottom: cy + 6.0 * s,
                        },
                        radiusX: 1.2 * s,
                        radiusY: 1.2 * s,
                    },
                    self.set_brush(play_col),
                );
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: center_x + 1.5 * s,
                            top: cy - 6.0 * s,
                            right: center_x + 4.5 * s,
                            bottom: cy + 6.0 * s,
                        },
                        radiusX: 1.2 * s,
                        radiusY: 1.2 * s,
                    },
                    self.set_brush(play_col),
                );
            } else {
                self.draw_filled_triangle(
                    D2D_POINT_2F { x: center_x - 4.0 * s, y: cy - 6.5 * s },
                    D2D_POINT_2F { x: center_x + 6.5 * s, y: cy },
                    D2D_POINT_2F { x: center_x - 4.0 * s, y: cy + 6.5 * s },
                    play_col,
                );
            }
            hits.push(HitRegion {
                left: center_x - 15.0 * s,
                top: cy - 15.0 * s,
                right: center_x + 15.0 * s,
                bottom: cy + 15.0 * s,
                action: UiAction::TogglePlay,
            });

            let next_cx = center_x + 42.0 * s;
            let next_hov = hovered == Some(UiAction::Next);
            self.draw_control_hover_bg(next_cx, cy, 13.0 * s, next_hov, false, accent);
            let next_col = rgba(1.0, 1.0, 1.0, if next_hov { 1.0 } else { 0.88 });
            self.draw_filled_triangle(
                D2D_POINT_2F { x: next_cx - 5.5 * s, y: cy - 4.5 * s },
                D2D_POINT_2F { x: next_cx + 0.5 * s, y: cy },
                D2D_POINT_2F { x: next_cx - 5.5 * s, y: cy + 4.5 * s },
                next_col,
            );
            self.draw_filled_triangle(
                D2D_POINT_2F { x: next_cx + 0.5 * s, y: cy - 4.5 * s },
                D2D_POINT_2F { x: next_cx + 6.5 * s, y: cy },
                D2D_POINT_2F { x: next_cx + 0.5 * s, y: cy + 4.5 * s },
                next_col,
            );
            hits.push(HitRegion {
                left: next_cx - 14.0 * s,
                top: cy - 14.0 * s,
                right: next_cx + 14.0 * s,
                bottom: cy + 14.0 * s,
                action: UiAction::Next,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_lyrics_region(
        &mut self,
        snap: &RenderSnapshot<'_>,
        active_idx: Option<usize>,
        effective_ms: i64,
        lyr_l: f32,
        lyr_r: f32,
        y_center: f32,
        accent: D2D1_COLOR_F,
        s: f32,
        single_line: bool,
    ) {
        let lyr_w = (lyr_r - lyr_l).max(60.0);
        let raw_t = (1.0 - snap.lyric_slide_px / 26.0).clamp(0.0, 1.0);
        // Smooth cubic-out curve for silky line-to-line glide & rise
        let enter_t = 1.0 - (1.0 - raw_t).powi(3);
        let slide = (1.0 - enter_t) * 22.0 * s;
        let enter_alpha = 0.28 + 0.72 * enter_t;
        let active_scale = 0.92 + 0.08 * enter_t;

        if snap.media.is_none() {
            self.draw_plain_text(
                "Play a song on Spotify",
                &self.fmt_card_dim,
                D2D_RECT_F {
                    left: lyr_l,
                    top: y_center - 16.0 * s,
                    right: lyr_r,
                    bottom: y_center + 16.0 * s,
                },
                rgba(1.0, 1.0, 1.0, 0.65),
            );
            return;
        }
        if snap.loading_lyrics {
            self.draw_plain_text(
                "Finding synced lyrics…",
                &self.fmt_card_dim,
                D2D_RECT_F {
                    left: lyr_l,
                    top: y_center - 15.0 * s,
                    right: lyr_r,
                    bottom: y_center + 15.0 * s,
                },
                rgba(1.0, 1.0, 1.0, 0.65),
            );
            return;
        }
        if snap.lyrics.instrumental {
            self.draw_plain_text(
                "♪ Instrumental",
                &self.fmt_card_active,
                D2D_RECT_F {
                    left: lyr_l,
                    top: y_center - 17.0 * s,
                    right: lyr_r,
                    bottom: y_center + 17.0 * s,
                },
                rgba(1.0, 1.0, 1.0, 0.90),
            );
            return;
        }
        if snap.lyrics.lines.is_empty() {
            self.draw_plain_text(
                if snap.lyrics.plain_lyrics.is_some() {
                    "Unsynced lyrics only"
                } else {
                    "Lyrics not available"
                },
                &self.fmt_card_dim,
                D2D_RECT_F {
                    left: lyr_l,
                    top: y_center - 16.0 * s,
                    right: lyr_r,
                    bottom: y_center + 16.0 * s,
                },
                rgba(1.0, 1.0, 1.0, 0.48),
            );
            return;
        }

        let cur = active_idx.unwrap_or(0);
        let interlude = interlude_line(&snap.lyrics.lines, effective_ms);
        let font_key = snap.settings.lyrics_font_px;
        let mode = snap.settings.romaji_mode;
        // During an interlude the line just sung moves up and the dots take its place.
        let prev_idx = match (&interlude, active_idx) {
            (Some(_), idx) => idx,
            (None, idx) => idx.and_then(|i| i.checked_sub(1)),
        };
        if !single_line {
            if let Some(prev_idx) = prev_idx {
                let prev_line = &snap.lyrics.lines[prev_idx];
                // Overlapping vocals: keep the earlier line bright while it is still being sung.
                let still_sung = prev_line.end_ms > effective_ms;
                let fmt = self.fmt_card_dim.clone();
                let prev_alpha = if still_sung {
                    0.80
                } else {
                    0.34 + 0.44 * (1.0 - enter_t)
                };
                if mode == RomajiMode::Both {
                    if let Some(prev_rom) = prev_line.romanized_text.as_deref() {
                        self.draw_fitted_text(
                            &prev_line.text,
                            &fmt,
                            D2D_RECT_F {
                                left: lyr_l,
                                top: y_center - 62.0 * s + slide,
                                right: lyr_r,
                                bottom: y_center - 41.0 * s + slide,
                            },
                            rgba(1.0, 1.0, 1.0, prev_alpha),
                            font_key,
                        );
                        let rom_fmt = self.fmt_card_romaji.clone();
                        self.draw_fitted_text(
                            prev_rom,
                            &rom_fmt,
                            D2D_RECT_F {
                                left: lyr_l,
                                top: y_center - 43.0 * s + slide,
                                right: lyr_r,
                                bottom: y_center - 25.0 * s + slide,
                            },
                            rgba(1.0, 1.0, 1.0, prev_alpha * 0.72),
                            font_key,
                        );
                    } else {
                        self.draw_fitted_text(
                            &prev_line.text,
                            &fmt,
                            D2D_RECT_F {
                                left: lyr_l,
                                top: y_center - 54.0 * s + slide,
                                right: lyr_r,
                                bottom: y_center - 24.0 * s + slide,
                            },
                            rgba(1.0, 1.0, 1.0, prev_alpha),
                            font_key,
                        );
                    }
                } else {
                    let prev_txt = if mode == RomajiMode::Romaji {
                        prev_line.romanized_text.as_deref().unwrap_or(&prev_line.text)
                    } else {
                        prev_line.text.as_str()
                    };
                    self.draw_fitted_text(
                        prev_txt,
                        &fmt,
                        D2D_RECT_F {
                            left: lyr_l,
                            top: y_center - 54.0 * s + slide,
                            right: lyr_r,
                            bottom: y_center - 24.0 * s + slide,
                        },
                        rgba(1.0, 1.0, 1.0, prev_alpha),
                        font_key,
                    );
                }
            }
        }

        let active_line = interlude.as_ref().unwrap_or(&snap.lyrics.lines[cur]);
        let has_rom = active_line.romanized_text.is_some();

        if active_idx.is_some() || interlude.is_some() {
            if active_scale < 0.999 {
                let mat = Matrix3x2 {
                    M11: active_scale,
                    M12: 0.0,
                    M21: 0.0,
                    M22: active_scale,
                    M31: lyr_l * (1.0 - active_scale),
                    M32: y_center * (1.0 - active_scale),
                };
                unsafe {
                    self.dc_rt.SetTransform(&mat);
                }
            }
            if has_rom && mode == RomajiMode::Both {
                let active_rect = D2D_RECT_F {
                    left: lyr_l,
                    top: y_center - 24.0 * s + slide,
                    right: lyr_r,
                    bottom: y_center + 10.0 * s + slide,
                };
                if let Some(layout) = Self::get_or_build_layout(
                    &self.dwrite_factory,
                    &mut self.cached_karaoke_key,
                    &mut self.cached_karaoke_layout,
                    &active_line.text,
                    &self.fmt_card_active,
                    lyr_w,
                    34.0 * s,
                    font_key,
                ) {
                    self.draw_karaoke_layout(
                        &layout,
                        &active_line.words,
                        effective_ms,
                        active_rect,
                        rgba(1.0, 1.0, 1.0, 0.98),
                        rgba(1.0, 1.0, 1.0, 0.42),
                        snap.settings.karaoke_effect,
                        s,
                        snap.anim_time_sec,
                        enter_alpha,
                    );
                }
                if let Some(rom) = &active_line.romanized_text {
                    let rom_rect = D2D_RECT_F {
                        left: lyr_l,
                        top: y_center + 8.0 * s + slide,
                        right: lyr_r,
                        bottom: y_center + 34.0 * s + slide,
                    };
                    if let Some(rlayout) = Self::get_or_build_layout(
                        &self.dwrite_factory,
                        &mut self.cached_romaji_key,
                        &mut self.cached_romaji_layout,
                        rom,
                        &self.fmt_card_romaji,
                        lyr_w,
                        26.0 * s,
                        font_key,
                    ) {
                        self.draw_karaoke_layout(
                            &rlayout,
                            &active_line.romanized_words,
                            effective_ms,
                            rom_rect,
                            rgba(accent.r, accent.g, accent.b, 0.96),
                            rgba(1.0, 1.0, 1.0, 0.36),
                            snap.settings.karaoke_effect,
                            s,
                            snap.anim_time_sec,
                            enter_alpha,
                        );
                    }
                }
            } else {
                let (txt, words) = if has_rom && mode == RomajiMode::Romaji {
                    (
                        active_line.romanized_text.as_deref().unwrap_or(&active_line.text),
                        active_line.romanized_words.as_slice(),
                    )
                } else {
                    (active_line.text.as_str(), active_line.words.as_slice())
                };
                let active_rect = D2D_RECT_F {
                    left: lyr_l,
                    top: y_center - 20.0 * s + slide,
                    right: lyr_r,
                    bottom: y_center + 24.0 * s + slide,
                };
                if let Some(layout) = Self::get_or_build_layout(
                    &self.dwrite_factory,
                    &mut self.cached_karaoke_key,
                    &mut self.cached_karaoke_layout,
                    txt,
                    &self.fmt_card_active,
                    lyr_w,
                    44.0 * s,
                    font_key,
                ) {
                    self.draw_karaoke_layout(
                        &layout,
                        words,
                        effective_ms,
                        active_rect,
                        rgba(1.0, 1.0, 1.0, 0.98),
                        rgba(1.0, 1.0, 1.0, 0.42),
                        snap.settings.karaoke_effect,
                        s,
                        snap.anim_time_sec,
                        enter_alpha,
                    );
                }
            }
            if active_scale < 0.999 {
                unsafe {
                    self.dc_rt.SetTransform(&Matrix3x2::identity());
                }
            }
        } else {
            let fmt = self.fmt_card_dim.clone();
            if has_rom && mode == RomajiMode::Both {
                self.draw_fitted_text(
                    &active_line.text,
                    &fmt,
                    D2D_RECT_F {
                        left: lyr_l,
                        top: y_center - 24.0 * s,
                        right: lyr_r,
                        bottom: y_center + 4.0 * s,
                    },
                    rgba(1.0, 1.0, 1.0, 0.56),
                    font_key,
                );
                if let Some(rom) = active_line.romanized_text.as_deref() {
                    let rom_fmt = self.fmt_card_romaji.clone();
                    self.draw_fitted_text(
                        rom,
                        &rom_fmt,
                        D2D_RECT_F {
                            left: lyr_l,
                            top: y_center + 4.0 * s,
                            right: lyr_r,
                            bottom: y_center + 28.0 * s,
                        },
                        rgba(accent.r, accent.g, accent.b, 0.56),
                        font_key,
                    );
                }
            } else {
                let preview_txt = if has_rom && mode == RomajiMode::Romaji {
                    active_line
                        .romanized_text
                        .as_deref()
                        .unwrap_or(&active_line.text)
                } else {
                    active_line.text.as_str()
                };
                self.draw_fitted_text(
                    preview_txt,
                    &fmt,
                    D2D_RECT_F {
                        left: lyr_l,
                        top: y_center - 20.0 * s,
                        right: lyr_r,
                        bottom: y_center + 22.0 * s,
                    },
                    rgba(1.0, 1.0, 1.0, 0.56),
                    font_key,
                );
            }
        }

        let mut next_top = 36.0;
        if let (Some(backing), true) = (&active_line.background, active_idx.is_some()) {
            let top = if has_rom && mode == RomajiMode::Both { 32.0 } else { 16.0 };
            next_top = f32::max(next_top, top + 20.0);
            let rect = D2D_RECT_F {
                left: lyr_l,
                top: y_center + top * s + slide,
                right: lyr_r,
                bottom: y_center + (top + 20.0) * s + slide,
            };
            let fmt = self.fmt_card_romaji.clone();
            self.draw_backing_vocal(
                backing,
                effective_ms,
                rect,
                &fmt,
                snap.settings,
                s,
                snap.anim_time_sec,
                enter_alpha,
            );
        }

        if !single_line {
            let next_idx = match (active_idx, &interlude) {
                (Some(_), _) => cur + 1,
                (None, Some(_)) => 0,
                (None, None) => 1,
            };
            if let Some(next_line) = snap.lyrics.lines.get(next_idx) {
                let fmt = self.fmt_card_dim.clone();
                if mode == RomajiMode::Both {
                    if let Some(next_rom) = next_line.romanized_text.as_deref() {
                        self.draw_fitted_text(
                            &next_line.text,
                            &fmt,
                            D2D_RECT_F {
                                left: lyr_l,
                                top: y_center + next_top * s + slide,
                                right: lyr_r,
                                bottom: y_center + (next_top + 21.0) * s + slide,
                            },
                            rgba(1.0, 1.0, 1.0, 0.36),
                            font_key,
                        );
                        let rom_fmt = self.fmt_card_romaji.clone();
                        self.draw_fitted_text(
                            next_rom,
                            &rom_fmt,
                            D2D_RECT_F {
                                left: lyr_l,
                                top: y_center + (next_top + 19.0) * s + slide,
                                right: lyr_r,
                                bottom: y_center + (next_top + 37.0) * s + slide,
                            },
                            rgba(1.0, 1.0, 1.0, 0.28),
                            font_key,
                        );
                    } else {
                        self.draw_fitted_text(
                            &next_line.text,
                            &fmt,
                            D2D_RECT_F {
                                left: lyr_l,
                                top: y_center + next_top * s + slide,
                                right: lyr_r,
                                bottom: y_center + (next_top + 30.0) * s + slide,
                            },
                            rgba(1.0, 1.0, 1.0, 0.34),
                            font_key,
                        );
                    }
                } else {
                    let next_txt = if mode == RomajiMode::Romaji {
                        next_line.romanized_text.as_deref().unwrap_or(&next_line.text)
                    } else {
                        next_line.text.as_str()
                    };
                    self.draw_fitted_text(
                        next_txt,
                        &fmt,
                        D2D_RECT_F {
                            left: lyr_l,
                            top: y_center + next_top * s + slide,
                            right: lyr_r,
                            bottom: y_center + (next_top + 30.0) * s + slide,
                        },
                        rgba(1.0, 1.0, 1.0, 0.34),
                        font_key,
                    );
                }
            }
        }
    }

    fn get_or_build_fitted_layout(
        &mut self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
        font_key: u32,
    ) -> Option<IDWriteTextLayout> {
        let w_key = max_w.round() as i32;
        let h_key = max_h.round() as i32;
        if let Some(idx) = self.cached_fitted.iter().position(|(k, _)| {
            k.0 == text && k.1 == w_key && k.2 == h_key && k.3 == font_key
        }) {
            return Some(self.cached_fitted[idx].1.clone());
        }
        let wtext: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&wtext, fmt, max_w.max(1.0), max_h.max(1.0))
        }
        .ok()?;
        fit_layout(&layout, fmt, wtext.len() as u32, max_w, max_h);
        if self.cached_fitted.len() >= 8 {
            self.cached_fitted.remove(0);
        }
        self.cached_fitted
            .push(((text.to_string(), w_key, h_key, font_key), layout.clone()));
        Some(layout)
    }

    /// Like `draw_plain_text`, but a long lyric shrinks instead of being cut off.
    fn draw_fitted_text(
        &mut self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: D2D1_COLOR_F,
        font_key: u32,
    ) {
        if text.is_empty() {
            return;
        }
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if let Some(layout) = self.get_or_build_fitted_layout(text, fmt, w, h, font_key) {
            unsafe {
                self.dc_rt.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    self.set_brush(color),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }

    fn draw_plain_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: D2D1_COLOR_F,
    ) {
        if text.is_empty() {
            return;
        }
        unsafe {
            let wtext: Vec<u16> = text.encode_utf16().collect();
            self.dc_rt.DrawText(
                &wtext,
                fmt,
                &rect,
                self.set_brush(color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn create_notch_geometry(
        &mut self,
        w: f32,
        h: f32,
        ear: f32,
        bottom_r: f32,
        flip_h: Option<f32>,
    ) -> windows::core::Result<ID2D1PathGeometry> {
        let key = (
            (w * 2.0).round() as i32,
            (h * 2.0).round() as i32,
            (ear * 2.0).round() as i32,
            (bottom_r * 2.0).round() as i32,
            flip_h.map_or(-1, |v| (v * 2.0).round() as i32),
        );
        if self.cached_notch_key == key {
            if let Some(geo) = &self.cached_notch_geo {
                return Ok(geo.clone());
            }
        }
        unsafe {
            let geo = self.d2d_factory.CreatePathGeometry()?;
            let sink = geo.Open()?;
            let body_l = ear;
            let body_r = w - ear;
            let br = bottom_r.min((body_r - body_l) * 0.45).min((h - ear) * 0.48);

            // Flush-edge notch with smooth concave outward-curving ears (Nusa ss1).
            // `flip_h` mirrors it vertically so it sits on the bottom edge instead.
            let pt = |x: f32, y: f32| D2D_POINT_2F {
                x,
                y: flip_h.map_or(y, |total| total - y),
            };
            sink.BeginFigure(pt(0.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(ear * 0.65, 0.0),
                point2: pt(body_l, ear * 0.35),
                point3: pt(body_l, ear),
            });
            sink.AddLine(pt(body_l, h - br));
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(body_l, h - br * 0.45),
                point2: pt(body_l + br * 0.45, h),
                point3: pt(body_l + br, h),
            });
            sink.AddLine(pt(body_r - br, h));
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(body_r - br * 0.45, h),
                point2: pt(body_r, h - br * 0.45),
                point3: pt(body_r, h - br),
            });
            sink.AddLine(pt(body_r, ear));
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(body_r, ear * 0.35),
                point2: pt(w - ear * 0.65, 0.0),
                point3: pt(w, 0.0),
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            self.cached_notch_key = key;
            self.cached_notch_geo = Some(geo.clone());
            Ok(geo)
        }
    }

    fn draw_filled_triangle(
        &self,
        p0: D2D_POINT_2F,
        p1: D2D_POINT_2F,
        p2: D2D_POINT_2F,
        color: D2D1_COLOR_F,
    ) {
        unsafe {
            let Ok(geo): windows::core::Result<ID2D1PathGeometry> =
                self.d2d_factory.CreatePathGeometry()
            else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(p1);
            sink.AddLine(p2);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.dc_rt.FillGeometry(&geo, self.set_brush(color), None);
        }
    }

    fn draw_control_hover_bg(&self, cx: f32, cy: f32, r: f32, hovered: bool, active: bool, accent: D2D1_COLOR_F) {
        if !hovered && !active {
            return;
        }
        let col = if hovered {
            rgba(1.0, 1.0, 1.0, 0.14)
        } else {
            rgba(accent.r, accent.g, accent.b, 0.18)
        };
        unsafe {
            self.dc_rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                self.set_brush(col),
            );
        }
    }

    fn draw_nusa_player_controls(
        &self,
        hits: &mut Vec<HitRegion>,
        body_left: f32,
        cy: f32,
        s: f32,
        is_playing: bool,
        romaji_mode: RomajiMode,
        hovered: Option<UiAction>,
        accent: D2D1_COLOR_F,
    ) {
        unsafe {
            // Far-left Romaji mode icon button (28x28 hit target)
            // Original: 文 (goresan/script), Romaji: A (huruf), Both: 文A (goresan + huruf)
            let ly_cx = body_left + 38.0 * s;
            let ly_hov = hovered == Some(UiAction::CycleRomaji);
            let ly_active = romaji_mode != RomajiMode::Original;
            self.draw_control_hover_bg(ly_cx, cy, 14.0 * s, ly_hov, ly_active, accent);

            let ly_col = if ly_active || ly_hov {
                rgba(1.0, 1.0, 1.0, 0.96)
            } else {
                rgba(1.0, 1.0, 1.0, 0.68)
            };
            let glyph = match romaji_mode {
                RomajiMode::Original => "文",
                RomajiMode::Romaji => "A",
                RomajiMode::Both => "文A",
            };
            self.draw_plain_text(
                glyph,
                &self.fmt_idle,
                D2D_RECT_F {
                    left: ly_cx - 15.0 * s,
                    top: cy - 12.0 * s,
                    right: ly_cx + 15.0 * s,
                    bottom: cy + 12.0 * s,
                },
                ly_col,
            );
            hits.push(HitRegion {
                left: ly_cx - 15.0 * s,
                top: cy - 15.0 * s,
                right: ly_cx + 15.0 * s,
                bottom: cy + 15.0 * s,
                action: UiAction::CycleRomaji,
            });

            // Prev button
            let prev_cx = body_left + 106.0 * s;
            let prev_hov = hovered == Some(UiAction::Prev);
            self.draw_control_hover_bg(prev_cx, cy, 14.0 * s, prev_hov, false, accent);
            let prev_col = if prev_hov {
                rgba(1.0, 1.0, 1.0, 1.0)
            } else {
                rgba(1.0, 1.0, 1.0, 0.90)
            };
            self.draw_filled_triangle(
                D2D_POINT_2F { x: prev_cx - 7.5 * s, y: cy },
                D2D_POINT_2F { x: prev_cx - 0.5 * s, y: cy - 5.0 * s },
                D2D_POINT_2F { x: prev_cx - 0.5 * s, y: cy + 5.0 * s },
                prev_col,
            );
            self.draw_filled_triangle(
                D2D_POINT_2F { x: prev_cx - 1.0 * s, y: cy },
                D2D_POINT_2F { x: prev_cx + 6.0 * s, y: cy - 5.0 * s },
                D2D_POINT_2F { x: prev_cx + 6.0 * s, y: cy + 5.0 * s },
                prev_col,
            );
            hits.push(HitRegion {
                left: prev_cx - 15.0 * s,
                top: cy - 15.0 * s,
                right: prev_cx + 15.0 * s,
                bottom: cy + 15.0 * s,
                action: UiAction::Prev,
            });

            // Play / Pause button
            let play_cx = body_left + 156.0 * s;
            let play_hov = hovered == Some(UiAction::TogglePlay);
            self.draw_control_hover_bg(play_cx, cy, 15.0 * s, play_hov, false, accent);
            let play_col = rgba(1.0, 1.0, 1.0, 0.98);
            if is_playing {
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: play_cx - 5.0 * s,
                            top: cy - 6.5 * s,
                            right: play_cx - 1.6 * s,
                            bottom: cy + 6.5 * s,
                        },
                        radiusX: 1.0 * s,
                        radiusY: 1.0 * s,
                    },
                    self.set_brush(play_col),
                );
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: play_cx + 1.6 * s,
                            top: cy - 6.5 * s,
                            right: play_cx + 5.0 * s,
                            bottom: cy + 6.5 * s,
                        },
                        radiusX: 1.0 * s,
                        radiusY: 1.0 * s,
                    },
                    self.set_brush(play_col),
                );
            } else {
                self.draw_filled_triangle(
                    D2D_POINT_2F { x: play_cx - 4.5 * s, y: cy - 7.0 * s },
                    D2D_POINT_2F { x: play_cx + 7.0 * s, y: cy },
                    D2D_POINT_2F { x: play_cx - 4.5 * s, y: cy + 7.0 * s },
                    play_col,
                );
            }
            hits.push(HitRegion {
                left: play_cx - 16.0 * s,
                top: cy - 16.0 * s,
                right: play_cx + 16.0 * s,
                bottom: cy + 16.0 * s,
                action: UiAction::TogglePlay,
            });

            // Next button
            let next_cx = body_left + 206.0 * s;
            let next_hov = hovered == Some(UiAction::Next);
            self.draw_control_hover_bg(next_cx, cy, 14.0 * s, next_hov, false, accent);
            let next_col = if next_hov {
                rgba(1.0, 1.0, 1.0, 1.0)
            } else {
                rgba(1.0, 1.0, 1.0, 0.90)
            };
            self.draw_filled_triangle(
                D2D_POINT_2F { x: next_cx - 6.0 * s, y: cy - 5.0 * s },
                D2D_POINT_2F { x: next_cx + 1.0 * s, y: cy },
                D2D_POINT_2F { x: next_cx - 6.0 * s, y: cy + 5.0 * s },
                next_col,
            );
            self.draw_filled_triangle(
                D2D_POINT_2F { x: next_cx + 0.5 * s, y: cy - 5.0 * s },
                D2D_POINT_2F { x: next_cx + 7.5 * s, y: cy },
                D2D_POINT_2F { x: next_cx + 0.5 * s, y: cy + 5.0 * s },
                next_col,
            );
            hits.push(HitRegion {
                left: next_cx - 15.0 * s,
                top: cy - 15.0 * s,
                right: next_cx + 15.0 * s,
                bottom: cy + 15.0 * s,
                action: UiAction::Next,
            });
        }
    }

    fn draw_pin_and_gear(
        &self,
        hits: &mut Vec<HitRegion>,
        body_right: f32,
        s: f32,
        pinned: bool,
        hovered: Option<UiAction>,
        accent: D2D1_COLOR_F,
    ) {
        unsafe {
            let cy = 22.0 * s;

            // Pin button (24x24) — universal pushpin icon
            let pin_cx = body_right - 74.0 * s;
            let pin_hov = hovered == Some(UiAction::TogglePin);
            self.draw_control_hover_bg(pin_cx, cy, 12.0 * s, pin_hov, pinned, accent);
            let pin_col = if pinned {
                accent
            } else if pin_hov {
                rgba(1.0, 1.0, 1.0, 0.96)
            } else {
                rgba(1.0, 1.0, 1.0, 0.55)
            };
            let stroke = (1.35 * s).max(1.0);
            if let Ok(geo) = self.d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geo.Open() {
                    sink.BeginFigure(
                        D2D_POINT_2F {
                            x: pin_cx - 3.2 * s,
                            y: cy - 5.2 * s,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(D2D_POINT_2F {
                        x: pin_cx + 3.2 * s,
                        y: cy - 5.2 * s,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: pin_cx + 2.5 * s,
                        y: cy - 1.0 * s,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: pin_cx + 4.4 * s,
                        y: cy + 1.2 * s,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: pin_cx - 4.4 * s,
                        y: cy + 1.2 * s,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: pin_cx - 2.5 * s,
                        y: cy - 1.0 * s,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    if pinned {
                        self.dc_rt.FillGeometry(&geo, self.set_brush(pin_col), None);
                    } else {
                        self.dc_rt
                            .DrawGeometry(&geo, self.set_brush(pin_col), stroke, None);
                    }
                }
            }
            self.dc_rt.DrawLine(
                D2D_POINT_2F {
                    x: pin_cx,
                    y: cy + 1.2 * s,
                },
                D2D_POINT_2F {
                    x: pin_cx,
                    y: cy + 6.4 * s,
                },
                self.set_brush(pin_col),
                stroke,
                None,
            );
            hits.push(HitRegion {
                left: pin_cx - 12.0 * s,
                top: cy - 12.0 * s,
                right: pin_cx + 12.0 * s,
                bottom: cy + 12.0 * s,
                action: UiAction::TogglePin,
            });

            // Settings Gear button (24x24) — universal 8-tooth cog icon
            let gear_cx = body_right - 47.0 * s;
            let gear_hov = hovered == Some(UiAction::OpenSettings);
            self.draw_control_hover_bg(gear_cx, cy, 12.0 * s, gear_hov, false, accent);
            let gear_col = if gear_hov {
                rgba(1.0, 1.0, 1.0, 0.98)
            } else {
                rgba(1.0, 1.0, 1.0, 0.55)
            };
            self.dc_rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: gear_cx, y: cy },
                    radiusX: 4.3 * s,
                    radiusY: 4.3 * s,
                },
                self.set_brush(gear_col),
                1.7 * s,
                None,
            );
            self.dc_rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: gear_cx, y: cy },
                    radiusX: 1.7 * s,
                    radiusY: 1.7 * s,
                },
                self.set_brush(gear_col),
                1.1 * s,
                None,
            );
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = ang.sin_cos();
                self.dc_rt.DrawLine(
                    D2D_POINT_2F {
                        x: gear_cx + cs * 4.7 * s,
                        y: cy + sn * 4.7 * s,
                    },
                    D2D_POINT_2F {
                        x: gear_cx + cs * 6.7 * s,
                        y: cy + sn * 6.7 * s,
                    },
                    self.set_brush(gear_col),
                    2.1 * s,
                    None,
                );
            }
            hits.push(HitRegion {
                left: gear_cx - 12.0 * s,
                top: cy - 12.0 * s,
                right: gear_cx + 12.0 * s,
                bottom: cy + 12.0 * s,
                action: UiAction::OpenSettings,
            });

            // Close / Exit button (24x24)
            let close_cx = body_right - 20.0 * s;
            let close_hov = hovered == Some(UiAction::Close);
            if close_hov {
                self.dc_rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: close_cx, y: cy },
                        radiusX: 12.0 * s,
                        radiusY: 12.0 * s,
                    },
                    self.set_brush(rgba(0.90, 0.26, 0.26, 0.85)),
                );
            }
            let close_col = if close_hov {
                rgba(1.0, 1.0, 1.0, 1.0)
            } else {
                rgba(1.0, 1.0, 1.0, 0.55)
            };
            self.dc_rt.DrawLine(
                D2D_POINT_2F { x: close_cx - 3.8 * s, y: cy - 3.8 * s },
                D2D_POINT_2F { x: close_cx + 3.8 * s, y: cy + 3.8 * s },
                self.set_brush(close_col),
                1.5 * s,
                None,
            );
            self.dc_rt.DrawLine(
                D2D_POINT_2F { x: close_cx + 3.8 * s, y: cy - 3.8 * s },
                D2D_POINT_2F { x: close_cx - 3.8 * s, y: cy + 3.8 * s },
                self.set_brush(close_col),
                1.5 * s,
                None,
            );
            hits.push(HitRegion {
                left: close_cx - 12.0 * s,
                top: cy - 12.0 * s,
                right: close_cx + 12.0 * s,
                bottom: cy + 12.0 * s,
                action: UiAction::Close,
            });
        }
    }

    fn draw_hover_tooltip(
        &self,
        hits: &[HitRegion],
        hovered: Option<UiAction>,
        pinned: bool,
        is_playing: bool,
        bounds_l: f32,
        bounds_r: f32,
        bounds_h: f32,
        s: f32,
    ) {
        let Some(act) = hovered else {
            return;
        };
        let label = match act {
            UiAction::TogglePin => {
                if pinned {
                    "Unpin"
                } else {
                    "Pin"
                }
            }
            UiAction::OpenSettings => "Settings",
            UiAction::Close => "Close",
            UiAction::Prev => "Previous",
            UiAction::TogglePlay => {
                if is_playing {
                    "Pause"
                } else {
                    "Play"
                }
            }
            UiAction::Next => "Next",
            UiAction::CycleRomaji => "Romanization",
            UiAction::SeekBar => return,
        };
        let Some(hit) = hits.iter().find(|h| h.action == act) else {
            return;
        };

        let tip_w = (label.len() as f32 * 5.4 + 12.0) * s;
        let tip_h = 18.0 * s;
        let cx = (hit.left + hit.right) * 0.5;
        let pad = 6.0 * s;
        let left = (cx - tip_w * 0.5)
            .clamp(bounds_l + pad, (bounds_r - pad - tip_w).max(bounds_l + pad));
        let top = if hit.bottom + 4.0 * s + tip_h <= bounds_h - 4.0 * s {
            hit.bottom + 4.0 * s
        } else {
            (hit.top - 4.0 * s - tip_h).max(4.0 * s)
        };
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
        self.draw_plain_text(label, &self.fmt_tooltip, rect, rgba(1.0, 1.0, 1.0, 0.94));
    }

    pub fn render_to_window(
        &mut self,
        hwnd: HWND,
        snap: &RenderSnapshot<'_>,
    ) -> Vec<HitRegion> {
        let w = snap.cur_w_px.max(32);
        let h = snap.cur_h_px.max(24);
        let s = snap.scale;
        let is_idle = snap.media.is_none();

        // Allocate up to the expanded dimensions for the current scale once so morph frames never
        // reallocate CreateDIBSection mid-animation on high-DPI or >100% scaled displays.
        let max_w = ((612.0 * s).ceil() as i32).max(w);
        let max_h = ((195.0 * s).ceil() as i32).max(h);
        self.ensure_surface_capacity(max_w, max_h);
        if self.mem_dc.is_invalid() {
            return Vec::new();
        }
        self.sync_formats(s, snap.settings.lyrics_font_px);

        let mut hits = Vec::new();
        let accent = match snap.settings.accent_mode {
            AccentMode::Fixed([r, g, b]) => {
                rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
            }
            AccentMode::AlbumArt => snap
                .media
                .and_then(|m| m.album_art.as_ref())
                .and_then(|a| a.accent_rgb)
                .map(|(r, g, b)| rgba(r, g, b, 1.0))
                .unwrap_or_else(|| rgba(0.42, 0.38, 0.96, 1.0)),
        };

        let palette = snap
            .media
            .and_then(|m| m.album_art.as_ref())
            .map(|a| a.palette)
            .unwrap_or([
                (accent.r * 0.75, accent.g * 0.75, accent.b * 0.75),
                (accent.r * 0.55, accent.g * 0.65, accent.b * 0.85),
                (accent.r * 0.35, accent.g * 0.35, accent.b * 0.55),
                (accent.r * 0.60, accent.g * 0.45, accent.b * 0.75),
            ]);

        let opacity = snap.settings.opacity_pct as f32 / 100.0;
        let track_key = snap.media.map(MediaState::track_key).unwrap_or_default();
        let effective_ms = snap.display_ms + snap.settings.effective_offset_ms(&track_key);
        let active_idx = find_active_line_index(&snap.lyrics.lines, effective_ms);

        let is_floating = snap.settings.island_position.is_floating();
        let draw_expanded = snap.is_expanded && snap.morph_t >= 0.45;
        let ear_px = if draw_expanded && !is_floating {
            16.0 * s * ((snap.morph_t - 0.45) / 0.55).clamp(0.0, 1.0)
        } else {
            0.0
        };

        unsafe {
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            if self.dc_rt.BindDC(self.mem_dc, &bind_rect).is_err() {
                return hits;
            }
            self.sync_album_art_bitmap(snap.media);

            self.dc_rt.BeginDraw();
            self.dc_rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));

            let wf = w as f32;
            let hf = h as f32;

            if draw_expanded {
                let (body_left, body_right, notch_h) = if is_floating {
                    let pad = 1.5 * s;
                    let card_rect = D2D_RECT_F {
                        left: pad,
                        top: pad,
                        right: wf - pad,
                        bottom: hf - pad,
                    };
                    let rr = D2D1_ROUNDED_RECT {
                        rect: card_rect,
                        radiusX: snap.cur_radius_px,
                        radiusY: snap.cur_radius_px,
                    };
                    self.dc_rt.FillRoundedRectangle(
                        &rr,
                        self.set_brush(rgba(0.031, 0.031, 0.043, opacity)),
                    );
                    if snap.media.is_some() {
                        if let Ok(card_geo) = self.d2d_factory.CreateRoundedRectangleGeometry(&rr) {
                            let card_clip: ID2D1Geometry = card_geo.into();
                            self.draw_bg_effect(
                                card_rect,
                                &card_clip,
                                snap.settings.bg_effect,
                                accent,
                                palette,
                                opacity,
                                snap.anim_time_sec,
                            );
                        }
                    }
                    self.dc_rt.DrawRoundedRectangle(
                        &rr,
                        self.set_brush(rgba(1.0, 1.0, 1.0, 0.12 * opacity)),
                        1.0,
                        None,
                    );
                    (pad, wf - pad, (hf - pad * 2.0).max(40.0))
                } else {
                    let body_left = ear_px;
                    let body_right = wf - ear_px;
                    let notch_h = (hf - 3.0 * s).max(40.0);
                    let at_bottom = snap.settings.island_position.is_bottom();
                    let notch_top = if at_bottom { hf - notch_h } else { 0.0 };

                    if let Ok(notch_geo) = self.create_notch_geometry(
                        wf,
                        notch_h,
                        ear_px,
                        26.0 * s,
                        at_bottom.then_some(hf),
                    ) {
                        // Base #08080B notch surface
                        self.dc_rt.FillGeometry(
                            &notch_geo,
                            self.set_brush(rgba(0.031, 0.031, 0.043, opacity)),
                            None,
                        );

                        // Dynamic background effect (Animated / Ambient / Solid)
                        if snap.media.is_some() {
                            let notch_clip: ID2D1Geometry = notch_geo.clone().into();
                            self.draw_bg_effect(
                                D2D_RECT_F {
                                    left: 0.0,
                                    top: notch_top,
                                    right: wf,
                                    bottom: notch_top + notch_h,
                                },
                                &notch_clip,
                                snap.settings.bg_effect,
                                accent,
                                palette,
                                opacity,
                                snap.anim_time_sec,
                            );
                        }

                        // Subtle inner rim on the notch
                        self.dc_rt.DrawGeometry(
                            &notch_geo,
                            self.set_brush(rgba(1.0, 1.0, 1.0, 0.10 * opacity)),
                            1.0,
                            None,
                        );
                    }
                    (body_left, body_right, notch_h)
                };

                self.draw_pin_and_gear(
                    &mut hits,
                    body_right,
                    s,
                    snap.settings.pinned_expanded,
                    snap.hovered_action,
                    accent,
                );

                let (title, artist_album, is_playing) = match snap.media {
                    Some(m) => {
                        let sub = if m.album.is_empty() {
                            m.artist.clone()
                        } else {
                            format!("{} — {}", m.artist, m.album)
                        };
                        (m.title.as_str(), sub, m.is_playing)
                    }
                    None => ("Auri", "Waiting for Spotify".to_string(), false),
                };

                let dur_ms = snap.media.map(|m| m.duration_ms).unwrap_or(0);
                let clamped_ms = if dur_ms > 0 {
                    snap.display_ms.clamp(0, dur_ms)
                } else {
                    snap.display_ms.max(0)
                };
                let pct = if dur_ms > 0 {
                    (clamped_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let rem_label = if dur_ms > 0 {
                    format!("-{}", format_time(dur_ms.saturating_sub(clamped_ms)))
                } else {
                    "-0:00".to_string()
                };
                let body_cx = (body_left + body_right) * 0.5;

                match snap.settings.player_layout {
                    PlayerLayout::SideBySide => {
                        let div_x = body_left + 276.0 * s;
                        self.dc_rt.FillRectangle(
                            &D2D_RECT_F {
                                left: div_x,
                                top: 22.0 * s,
                                right: div_x + 1.0,
                                bottom: notch_h - 22.0 * s,
                            },
                            self.set_brush(rgba(1.0, 1.0, 1.0, 0.10 * opacity)),
                        );

                        self.draw_rounded_album_art(
                            D2D_RECT_F {
                                left: body_left + 22.0 * s,
                                top: 20.0 * s,
                                right: body_left + 86.0 * s,
                                bottom: 84.0 * s,
                            },
                            14.0 * s,
                            accent,
                        );
                        self.draw_plain_text(
                            title,
                            &self.fmt_title,
                            D2D_RECT_F {
                                left: body_left + 98.0 * s,
                                top: 30.0 * s,
                                right: body_left + 264.0 * s,
                                bottom: 52.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.98),
                        );
                        self.draw_plain_text(
                            &artist_album,
                            &self.fmt_artist,
                            D2D_RECT_F {
                                left: body_left + 98.0 * s,
                                top: 52.0 * s,
                                right: body_left + 264.0 * s,
                                bottom: 72.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.56),
                        );

                        let prog_y = 109.0 * s;
                        self.draw_plain_text(
                            &format_time(clamped_ms),
                            &self.fmt_time_left,
                            D2D_RECT_F {
                                left: body_left + 22.0 * s,
                                top: prog_y - 8.0 * s,
                                right: body_left + 60.0 * s,
                                bottom: prog_y + 8.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.72),
                        );
                        self.draw_plain_text(
                            &rem_label,
                            &self.fmt_time_right,
                            D2D_RECT_F {
                                left: body_left + 216.0 * s,
                                top: prog_y - 8.0 * s,
                                right: body_left + 262.0 * s,
                                bottom: prog_y + 8.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.62),
                        );
                        self.draw_glowing_progress_bar(
                            body_left + 64.0 * s,
                            body_left + 212.0 * s,
                            prog_y,
                            4.5 * s,
                            pct,
                            accent,
                            s,
                            snap.seeking || snap.hovered_action == Some(UiAction::SeekBar),
                            &mut hits,
                        );

                        self.draw_nusa_player_controls(
                            &mut hits,
                            body_left,
                            149.0 * s,
                            s,
                            is_playing,
                            snap.settings.romaji_mode,
                            snap.hovered_action,
                            accent,
                        );
                        self.draw_lyrics_region(
                            snap,
                            active_idx,
                            effective_ms,
                            body_left + 294.0 * s,
                            (body_right - 20.0 * s).max(body_left + 354.0 * s),
                            96.0 * s,
                            accent,
                            s,
                            false,
                        );
                    }
                    PlayerLayout::Classic => {
                        self.draw_rounded_album_art(
                            D2D_RECT_F {
                                left: body_left + 34.0 * s,
                                top: 34.0 * s,
                                right: body_left + 152.0 * s,
                                bottom: 152.0 * s,
                            },
                            18.0 * s,
                            accent,
                        );
                        let col_l = body_left + 178.0 * s;
                        let col_r = body_right - 34.0 * s;
                        self.draw_plain_text(
                            title,
                            &self.fmt_card_active,
                            D2D_RECT_F {
                                left: col_l,
                                top: 40.0 * s,
                                right: col_r - 70.0 * s,
                                bottom: 68.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.98),
                        );
                        self.draw_plain_text(
                            &artist_album,
                            &self.fmt_artist,
                            D2D_RECT_F {
                                left: col_l,
                                top: 70.0 * s,
                                right: col_r,
                                bottom: 92.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.62),
                        );
                        let prog_y = 110.0 * s;
                        self.draw_plain_text(
                            &format_time(clamped_ms),
                            &self.fmt_time_left,
                            D2D_RECT_F {
                                left: col_l,
                                top: prog_y - 8.0 * s,
                                right: col_l + 40.0 * s,
                                bottom: prog_y + 8.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.72),
                        );
                        self.draw_plain_text(
                            &rem_label,
                            &self.fmt_time_right,
                            D2D_RECT_F {
                                left: col_r - 44.0 * s,
                                top: prog_y - 8.0 * s,
                                right: col_r,
                                bottom: prog_y + 8.0 * s,
                            },
                            rgba(1.0, 1.0, 1.0, 0.62),
                        );
                        self.draw_glowing_progress_bar(
                            col_l + 44.0 * s,
                            col_r - 48.0 * s,
                            prog_y,
                            5.0 * s,
                            pct,
                            accent,
                            s,
                            snap.seeking || snap.hovered_action == Some(UiAction::SeekBar),
                            &mut hits,
                        );
                        self.draw_compact_transport(
                            &mut hits,
                            (col_l + col_r) * 0.5,
                            148.0 * s,
                            s,
                            is_playing,
                            snap.hovered_action,
                            accent,
                        );
                    }
                    PlayerLayout::LyricsBar => {
                        let art_sz = 48.0 * s;
                        self.draw_rounded_album_art(
                            D2D_RECT_F {
                                left: body_cx - art_sz * 0.5,
                                top: 18.0 * s,
                                right: body_cx + art_sz * 0.5,
                                bottom: 18.0 * s + art_sz,
                            },
                            11.0 * s,
                            accent,
                        );
                        self.draw_lyrics_region(
                            snap,
                            active_idx,
                            effective_ms,
                            body_left + 44.0 * s,
                            body_right - 44.0 * s,
                            106.0 * s,
                            accent,
                            s,
                            true,
                        );
                        self.draw_glowing_progress_bar(
                            body_left + 44.0 * s,
                            body_right - 44.0 * s,
                            154.0 * s,
                            5.5 * s,
                            pct,
                            accent,
                            s,
                            snap.seeking || snap.hovered_action == Some(UiAction::SeekBar),
                            &mut hits,
                        );
                    }
                }
                if snap.show_tooltip {
                    self.draw_hover_tooltip(
                        &hits,
                        snap.hovered_action,
                        snap.settings.pinned_expanded,
                        is_playing,
                        body_left,
                        body_right,
                        hf,
                        s,
                    );
                }
            } else {
                // CLOSED PILL (Idle 112x34 or Live Music Pill 460x44 / 460x52)
                let pad = 1.5 * s;
                let pill_rect = D2D_RECT_F {
                    left: pad,
                    top: pad,
                    right: wf - pad,
                    bottom: hf - pad,
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect: pill_rect,
                    radiusX: snap.cur_radius_px,
                    radiusY: snap.cur_radius_px,
                };

                self.dc_rt.FillRoundedRectangle(
                    &rr,
                    self.set_brush(rgba(0.031, 0.031, 0.043, opacity)),
                );
                if snap.media.is_some() && snap.settings.bg_effect != BgEffect::Solid {
                    if let Ok(pill_geo) = self.d2d_factory.CreateRoundedRectangleGeometry(&rr) {
                        let pill_clip: ID2D1Geometry = pill_geo.into();
                        self.draw_bg_effect(
                            pill_rect,
                            &pill_clip,
                            snap.settings.bg_effect,
                            accent,
                            palette,
                            opacity,
                            snap.anim_time_sec,
                        );
                    }
                }
                self.dc_rt.DrawRoundedRectangle(
                    &rr,
                    self.set_brush(rgba(1.0, 1.0, 1.0, 0.12 * opacity)),
                    1.0,
                    None,
                );

                if is_idle {
                    let pulse = 0.50 + 0.50 * (snap.anim_time_sec * 2.2).sin().abs();
                    self.dc_rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: 16.0 * s,
                                y: hf * 0.5,
                            },
                            radiusX: 3.0 * s,
                            radiusY: 3.0 * s,
                        },
                        self.set_brush(rgba(accent.r, accent.g, accent.b, pulse)),
                    );
                    self.draw_plain_text(
                        "Auri",
                        &self.fmt_idle,
                        D2D_RECT_F {
                            left: 22.0 * s,
                            top: 2.0,
                            right: wf - 10.0 * s,
                            bottom: hf - 2.0,
                        },
                        rgba(1.0, 1.0, 1.0, 0.88),
                    );
                } else if let Some(media) = snap.media {
                    let is_karaoke_pill = snap.settings.pill_style == PillStyle::Karaoke;
                    let art_sz = if is_karaoke_pill {
                        (hf - 16.0 * s).clamp(34.0 * s, 58.0 * s)
                    } else {
                        26.0 * s
                    };
                    let art_y = (hf - art_sz) * 0.5;
                    let art_left = if is_karaoke_pill { art_y } else { 10.0 * s };
                    let art_rect = D2D_RECT_F {
                        left: art_left,
                        top: art_y,
                        right: art_left + art_sz,
                        bottom: art_y + art_sz,
                    };
                    self.draw_rounded_album_art(art_rect, art_sz * 0.5, accent);

                    match snap.settings.pill_style {
                        PillStyle::MinimalArt => {
                            self.draw_plain_text(
                                &media.title,
                                &self.fmt_idle,
                                D2D_RECT_F {
                                    left: 42.0 * s,
                                    top: 2.0,
                                    right: wf - 38.0 * s,
                                    bottom: hf - 2.0,
                                },
                                rgba(1.0, 1.0, 1.0, 0.94),
                            );
                            self.draw_waveform(
                                wf - 29.0 * s,
                                hf * 0.5,
                                s,
                                media.is_playing,
                                snap.anim_time_sec,
                                accent,
                            );
                        }
                        PillStyle::Lyrics | PillStyle::Karaoke => {
                            let text_l = if is_karaoke_pill {
                                art_left + art_sz + 10.0 * s
                            } else {
                                44.0 * s
                            };
                            let text_r = (wf - if is_karaoke_pill { 40.0 * s } else { 36.0 * s })
                                .max(text_l + 40.0);
                            let active_fmt = if is_karaoke_pill {
                                self.fmt_karaoke_pill_lyric.clone()
                            } else {
                                self.fmt_pill_lyric.clone()
                            };
                            let romaji_fmt = if is_karaoke_pill {
                                self.fmt_karaoke_pill_romaji.clone()
                            } else {
                                self.fmt_pill_romaji.clone()
                            };
                            let next_fmt = if is_karaoke_pill {
                                self.fmt_karaoke_pill_next.clone()
                            } else {
                                self.fmt_pill_next.clone()
                            };

                            if snap.loading_lyrics {
                                self.draw_plain_text(
                                    &format!("{} — {}", media.title, media.artist),
                                    &active_fmt,
                                    D2D_RECT_F {
                                        left: text_l,
                                        top: 2.0,
                                        right: text_r,
                                        bottom: hf - 2.0,
                                    },
                                    rgba(1.0, 1.0, 1.0, 0.68),
                                );
                            } else if snap.lyrics.instrumental {
                                self.draw_plain_text(
                                    "♪ Instrumental",
                                    &active_fmt,
                                    D2D_RECT_F {
                                        left: text_l,
                                        top: 2.0,
                                        right: text_r,
                                        bottom: hf - 2.0,
                                    },
                                    rgba(1.0, 1.0, 1.0, 0.72),
                                );
                            } else if let Some((line, is_interlude)) = {
                                let interlude = interlude_line(&snap.lyrics.lines, effective_ms);
                                interlude
                                    .map(|l| (std::borrow::Cow::Owned(l), true))
                                    .or_else(|| {
                                        active_idx.map(|i| {
                                            (std::borrow::Cow::Borrowed(&snap.lyrics.lines[i]), false)
                                        })
                                    })
                            } {
                                let has_rom = line.romanized_text.is_some();
                                let mode = snap.settings.romaji_mode;
                                let font_key = snap.settings.lyrics_font_px
                                    + if is_karaoke_pill { 1000 } else { 0 };
                                let raw_t = (1.0 - snap.lyric_slide_px / 26.0).clamp(0.0, 1.0);
                                let ease = 1.0 - (1.0 - raw_t).powi(3);
                                let pill_enter_alpha = 0.36 + 0.64 * ease;
                                let pill_slide = (1.0 - ease) * (if is_karaoke_pill { 16.0 } else { 10.0 }) * s;
                                let pill_scale = if is_karaoke_pill {
                                    0.74 + 0.26 * ease
                                } else {
                                    0.92 + 0.08 * ease
                                };
                                let next_line = if is_karaoke_pill {
                                    let next_idx = if is_interlude {
                                        active_idx.map(|i| i + 1).unwrap_or(0)
                                    } else {
                                        active_idx.map(|i| i + 1).unwrap_or(1)
                                    };
                                    snap.lyrics.lines.get(next_idx)
                                } else {
                                    None
                                };
                                let stacked = has_rom && mode == RomajiMode::Both;
                                let text_cx = (text_l + text_r) * 0.5;
                                let active_cy = if stacked {
                                    if is_karaoke_pill { 25.0 * s } else { 21.0 * s }
                                } else if is_karaoke_pill {
                                    20.0 * s
                                } else {
                                    hf * 0.5
                                };

                                if pill_scale < 0.999 {
                                    let mat = Matrix3x2 {
                                        M11: pill_scale,
                                        M12: 0.0,
                                        M21: 0.0,
                                        M22: pill_scale,
                                        M31: text_cx * (1.0 - pill_scale),
                                        M32: active_cy * (1.0 - pill_scale),
                                    };
                                    self.dc_rt.SetTransform(&mat);
                                }

                                if stacked {
                                    let r1 = D2D_RECT_F {
                                        left: text_l,
                                        top: (if is_karaoke_pill { 3.0 } else { 4.0 }) * s + pill_slide,
                                        right: text_r,
                                        bottom: (if is_karaoke_pill { 29.0 } else { 26.0 }) * s + pill_slide,
                                    };
                                    if let Some(layout) = Self::get_or_build_layout(
                                        &self.dwrite_factory,
                                        &mut self.cached_karaoke_key,
                                        &mut self.cached_karaoke_layout,
                                        &line.text,
                                        &active_fmt,
                                        text_r - text_l,
                                        r1.bottom - r1.top,
                                        font_key,
                                    ) {
                                        self.draw_karaoke_layout(
                                            &layout,
                                            &line.words,
                                            effective_ms,
                                            r1,
                                            rgba(1.0, 1.0, 1.0, 0.98),
                                            rgba(1.0, 1.0, 1.0, 0.48),
                                            snap.settings.karaoke_effect,
                                            s,
                                            snap.anim_time_sec,
                                            pill_enter_alpha,
                                        );
                                    }
                                    if let Some(rom) = &line.romanized_text {
                                        let r2 = D2D_RECT_F {
                                            left: text_l,
                                            top: (if is_karaoke_pill { 28.0 } else { 25.0 }) * s + pill_slide,
                                            right: text_r,
                                            bottom: (if is_karaoke_pill { 49.0 } else { 47.0 }) * s + pill_slide,
                                        };
                                        if let Some(rlayout) = Self::get_or_build_layout(
                                            &self.dwrite_factory,
                                            &mut self.cached_romaji_key,
                                            &mut self.cached_romaji_layout,
                                            rom,
                                            &romaji_fmt,
                                            text_r - text_l,
                                            r2.bottom - r2.top,
                                            font_key,
                                        ) {
                                            self.draw_karaoke_layout(
                                                &rlayout,
                                                &line.romanized_words,
                                                effective_ms,
                                                r2,
                                                rgba(1.0, 1.0, 1.0, 0.90),
                                                rgba(1.0, 1.0, 1.0, 0.42),
                                                snap.settings.karaoke_effect,
                                                s,
                                                snap.anim_time_sec,
                                                pill_enter_alpha,
                                            );
                                        }
                                    }
                                } else {
                                    let (txt, words) = if has_rom && mode == RomajiMode::Romaji {
                                        (
                                            line.romanized_text.as_deref().unwrap_or(&line.text),
                                            line.romanized_words.as_slice(),
                                        )
                                    } else {
                                        (line.text.as_str(), line.words.as_slice())
                                    };
                                    let has_bottom_slot = is_karaoke_pill || line.background.is_some();
                                    let r1 = D2D_RECT_F {
                                        left: text_l,
                                        top: (if is_karaoke_pill { 4.0 * s } else { 2.0 }) + pill_slide,
                                        right: text_r,
                                        bottom: (if is_karaoke_pill {
                                            37.0 * s
                                        } else if has_bottom_slot {
                                            hf * 0.55
                                        } else {
                                            hf - 2.0
                                        }) + pill_slide,
                                    };
                                    if let Some(layout) = Self::get_or_build_layout(
                                        &self.dwrite_factory,
                                        &mut self.cached_karaoke_key,
                                        &mut self.cached_karaoke_layout,
                                        txt,
                                        &active_fmt,
                                        text_r - text_l,
                                        r1.bottom - r1.top,
                                        font_key,
                                    ) {
                                        self.draw_karaoke_layout(
                                            &layout,
                                            words,
                                            effective_ms,
                                            r1,
                                            rgba(1.0, 1.0, 1.0, 0.98),
                                            rgba(1.0, 1.0, 1.0, 0.48),
                                            snap.settings.karaoke_effect,
                                            s,
                                            snap.anim_time_sec,
                                            pill_enter_alpha,
                                        );
                                    }
                                }

                                if pill_scale < 0.999 {
                                    self.dc_rt.SetTransform(&Matrix3x2::identity());
                                }

                                // Smart bottom slot:
                                // - In Karaoke pill: shows active backing vocal while it is being sung,
                                //   otherwise shows a small subtle Next line preview that glides in from below.
                                // - In standard Lyrics pill: shows backing vocal whenever present.
                                let backing_active = line.background.as_deref().filter(|b| {
                                    !is_karaoke_pill
                                        || (effective_ms >= b.start_ms - 150
                                            && effective_ms <= b.end_ms + 250)
                                });
                                let next_glide = (1.0 - ease) * 7.0 * s;
                                let bottom_rect = D2D_RECT_F {
                                    left: text_l,
                                    top: (if is_karaoke_pill {
                                        if stacked { 49.0 * s } else { 36.0 * s }
                                    } else if stacked {
                                        46.0 * s
                                    } else {
                                        hf * 0.55
                                    }) + next_glide,
                                    right: text_r,
                                    bottom: hf - 3.0 * s + next_glide,
                                };
                                if let Some(backing) = backing_active {
                                    let fmt = if is_karaoke_pill {
                                        next_fmt.clone()
                                    } else {
                                        romaji_fmt.clone()
                                    };
                                    self.draw_backing_vocal(
                                        backing,
                                        effective_ms,
                                        bottom_rect,
                                        &fmt,
                                        snap.settings,
                                        s,
                                        snap.anim_time_sec,
                                        pill_enter_alpha,
                                    );
                                } else if let Some(next) = next_line {
                                    let next_txt = if mode == RomajiMode::Original {
                                        next.text.as_str()
                                    } else {
                                        next.romanized_text.as_deref().unwrap_or(&next.text)
                                    };
                                    self.draw_fitted_text(
                                        next_txt,
                                        &next_fmt,
                                        bottom_rect,
                                        rgba(1.0, 1.0, 1.0, 0.46 * ease),
                                        font_key,
                                    );
                                }
                            } else if let Some(first) = snap.lyrics.lines.first() {
                                let first_txt = if snap.settings.romaji_mode == RomajiMode::Romaji {
                                    first.romanized_text.as_deref().unwrap_or(&first.text)
                                } else {
                                    first.text.as_str()
                                };
                                self.draw_plain_text(
                                    &format!("♪ {first_txt}"),
                                    &active_fmt,
                                    D2D_RECT_F {
                                        left: text_l,
                                        top: 2.0,
                                        right: text_r,
                                        bottom: hf - 2.0,
                                    },
                                    rgba(1.0, 1.0, 1.0, 0.62),
                                );
                            } else {
                                self.draw_plain_text(
                                    &format!("{} — {}", media.title, media.artist),
                                    &self.fmt_pill_lyric,
                                    D2D_RECT_F {
                                        left: text_l,
                                        top: 2.0,
                                        right: text_r,
                                        bottom: hf - 2.0,
                                    },
                                    rgba(1.0, 1.0, 1.0, 0.85),
                                );
                            }

                            self.draw_waveform(
                                wf - 29.0 * s,
                                hf * 0.5,
                                s,
                                media.is_playing,
                                snap.anim_time_sec,
                                accent,
                            );
                        }
                    }
                }
            }

            let _ = self.dc_rt.EndDraw(None, None);

            let dst = POINT {
                x: snap.dst_x,
                y: snap.dst_y,
            };
            let src = POINT { x: 0, y: 0 };
            let sz = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: 1,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&sz),
                self.mem_dc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }

        hits
    }

    fn draw_rounded_album_art(&self, rect: D2D_RECT_F, radius: f32, accent: D2D1_COLOR_F) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            if let Some(bmp) = &self.cached_art_bmp {
                if let Ok(geo) = self.d2d_factory.CreateRoundedRectangleGeometry(&rr) {
                    let params = D2D1_LAYER_PARAMETERS {
                        contentBounds: rect,
                        geometricMask: std::mem::ManuallyDrop::new(Some(geo.into())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        ..Default::default()
                    };
                    self.dc_rt.PushLayer(&params, &self.layer);
                    std::mem::ManuallyDrop::into_inner(params.geometricMask);

                    self.dc_rt.DrawBitmap(
                        bmp,
                        Some(&rect),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                    self.dc_rt.PopLayer();
                }
            } else {
                self.dc_rt
                    .FillRoundedRectangle(&rr, self.set_brush(rgba(1.0, 1.0, 1.0, 0.08)));
                self.draw_plain_text("♪", &self.fmt_idle, rect, accent);
            }

            self.dc_rt
                .DrawRoundedRectangle(&rr, self.set_brush(rgba(1.0, 1.0, 1.0, 0.14)), 1.0, None);
        }
    }

    fn draw_waveform(
        &self,
        left: f32,
        cy: f32,
        s: f32,
        is_playing: bool,
        t: f32,
        accent: D2D1_COLOR_F,
    ) {
        unsafe {
            let color = if is_playing {
                accent
            } else {
                rgba(accent.r, accent.g, accent.b, 0.38)
            };
            let brush = self.set_brush(color);
            let env = [0.45f32, 0.78, 1.0, 0.78, 0.45];
            let phases = [0.2f32, 1.5, 0.0, 2.3, 0.9];
            let speeds = [6.4f32, 8.1, 7.2, 8.6, 6.1];
            for i in 0..5 {
                let norm = if is_playing {
                    (0.24 + 0.76 * ((t * speeds[i] + phases[i]).sin() * 0.5 + 0.5)) * env[i]
                } else {
                    0.22 * env[i]
                };
                let bar_h = (14.0 * s * norm).max(2.0 * s);
                let x = left + i as f32 * 3.8 * s;
                let y = cy - bar_h * 0.5;
                self.dc_rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + 2.0 * s,
                            bottom: y + bar_h,
                        },
                        radiusX: 1.0 * s,
                        radiusY: 1.0 * s,
                    },
                    brush,
                );
            }
        }
    }
}

impl Drop for IslandRenderer {
    fn drop(&mut self) {
        self.release_surface();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::DirectWrite::DWRITE_FACTORY_TYPE_SHARED;

    #[test]
    fn long_lyrics_shrink_until_they_fit() {
        let dw: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        let text: Vec<u16> = "You will never dominate, domino when I see you fall"
            .encode_utf16()
            .collect();
        for wrap in [true, false] {
            let fmt = make_text_format(
                &dw,
                24.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                wrap,
            )
            .unwrap();
            let layout = unsafe { dw.CreateTextLayout(&text, &fmt, 360.0, 48.0) }.unwrap();
            fit_layout(&layout, &fmt, text.len() as u32, 360.0, 48.0);
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let mut lines = [DWRITE_LINE_METRICS::default(); 8];
            let mut count = 0;
            unsafe {
                layout.GetMetrics(&mut metrics).unwrap();
                layout.GetLineMetrics(Some(&mut lines), &mut count).unwrap();
            }
            assert!(metrics.height <= 48.5 && metrics.width <= 360.5, "wrap={wrap}");
            assert!(lines[..count as usize].iter().all(|l| !l.isTrimmed.as_bool()));
        }
    }

    #[test]
    fn reuses_fitted_layouts_and_clears_them_on_format_change() {
        let mut r = IslandRenderer::new().unwrap();
        let fmt = r.fmt_card_dim.clone();
        let first = r
            .get_or_build_fitted_layout("Hello world", &fmt, 240.0, 30.0, 18)
            .unwrap();
        let second = r
            .get_or_build_fitted_layout("Hello world", &fmt, 240.0, 30.0, 18)
            .unwrap();
        assert_eq!(
            windows::core::Interface::as_raw(&first),
            windows::core::Interface::as_raw(&second)
        );
        r.sync_formats(1.25, 20);
        assert!(r.cached_fitted.is_empty());
    }
}
