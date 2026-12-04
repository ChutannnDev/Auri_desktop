use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    LoadIconW, PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, IDI_APPLICATION,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_NULL,
};

pub const WM_APP_TRAY: u32 = 0x8004;
pub const IDM_TRAY_SETTINGS: usize = 1001;
pub const IDM_TRAY_CLICK_THROUGH: usize = 1002;
pub const IDM_TRAY_QUIT: usize = 1003;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn sd_round_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sample_auri_icon(nx: f32, ny: f32) -> (f32, f32, f32, f32) {
    let d_sq = sd_round_box(nx, ny, 0.88, 0.88, 0.38);
    let sq_a = 1.0 - smoothstep(-0.04, 0.04, d_sq);
    if sq_a <= 0.001 {
        return (0.0, 0.0, 0.0, 0.0);
    }

    let g = ((nx + ny + 1.6) / 3.2).clamp(0.0, 1.0);
    let mut r = 0.055 + 0.025 * (1.0 - g);
    let mut gr = 0.060 + 0.055 * g;
    let mut b = 0.145 + 0.080 * (1.0 - g) + 0.055 * g;

    let d_ind = ((nx + 0.34) * 1.1).hypot((ny + 0.06) * 1.35);
    let ind_g = (-d_ind * d_ind * 2.6).exp() * 0.72;
    r += 0.36 * ind_g;
    gr += 0.24 * ind_g;
    b += 0.92 * ind_g;

    let d_cya = ((nx - 0.36) * 1.1).hypot((ny - 0.08) * 1.35);
    let cya_g = (-d_cya * d_cya * 2.6).exp() * 0.72;
    r += 0.04 * cya_g;
    gr += 0.78 * cya_g;
    b += 0.90 * cya_g;

    let d_pill = sd_round_box(nx, ny, 0.66, 0.31, 0.31);
    let pill_in = 1.0 - smoothstep(-0.03, 0.03, d_pill);
    if pill_in > 0.0 {
        r = r * (1.0 - 0.28 * pill_in) + 0.14 * pill_in;
        gr = gr * (1.0 - 0.28 * pill_in) + 0.17 * pill_in;
        b = b * (1.0 - 0.28 * pill_in) + 0.22 * pill_in;
    }
    let pill_border = (-((d_pill + 0.02) / 0.035).powi(2)).exp() * 0.56;
    r += 0.88 * pill_border;
    gr += 0.95 * pill_border;
    b += 1.00 * pill_border;

    let bars = [
        (-0.32f32, 0.10f32),
        (-0.11, 0.18),
        (0.11, 0.15),
        (0.32, 0.09),
    ];
    let bar_w = 0.055f32;
    let mut min_d = 10.0f32;
    for (bx, bh) in bars {
        min_d = min_d.min(sd_round_box(nx - bx, ny, bar_w, bh, bar_w));
    }
    let bar_a = 1.0 - smoothstep(-0.03, 0.03, min_d);
    if bar_a > 0.0 {
        r = r * (1.0 - bar_a) + 0.98 * bar_a;
        gr = gr * (1.0 - bar_a) + 0.99 * bar_a;
        b = b * (1.0 - bar_a) + 1.00 * bar_a;
    }

    (r.clamp(0.0, 1.0), gr.clamp(0.0, 1.0), b.clamp(0.0, 1.0), sq_a)
}

fn create_auri_tray_icon() -> HICON {
    unsafe {
        let size = 32i32;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(color_bmp) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        };

        if !bits.is_null() {
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
            for y in 0..size {
                for x in 0..size {
                    let (mut ar, mut ag, mut ab, mut aa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                    for sy in 0..2 {
                        let ny = ((y as f32 + (sy as f32 + 0.5) * 0.5) / size as f32) * 2.0 - 1.0;
                        for sx in 0..2 {
                            let nx = ((x as f32 + (sx as f32 + 0.5) * 0.5) / size as f32) * 2.0 - 1.0;
                            let (r, g, b, a) = sample_auri_icon(nx, ny);
                            ar += r * a;
                            ag += g * a;
                            ab += b * a;
                            aa += a;
                        }
                    }
                    let idx = ((y * size + x) * 4) as usize;
                    // Premultiplied BGRA
                    pixels[idx] = ((ab * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                    pixels[idx + 1] = ((ag * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                    pixels[idx + 2] = ((ar * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                    pixels[idx + 3] = ((aa * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        let mask_bmp: HBITMAP = CreateBitmap(size, size, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&ii)
            .unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        hicon
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let hicon = create_auri_tray_icon();
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: hicon,
            ..Default::default()
        };
        let tip = "Auri — Live Lyrics";
        for (i, ch) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() {
            nid.szTip[i] = ch;
        }
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
        Self { hwnd, hicon, added }
    }

    pub fn show_context_menu(&self, click_through_active: bool) {
        unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                return;
            };
            let lbl_settings = wide("Settings");
            let lbl_ct = wide("Click-through (Ctrl+Alt+L)");
            let lbl_quit = wide("Quit Auri");

            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                IDM_TRAY_SETTINGS,
                PCWSTR(lbl_settings.as_ptr()),
            );
            let ct_flags = MF_STRING | if click_through_active { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(
                hmenu,
                ct_flags,
                IDM_TRAY_CLICK_THROUGH,
                PCWSTR(lbl_ct.as_ptr()),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_QUIT, PCWSTR(lbl_quit.as_ptr()));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: 1,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}
