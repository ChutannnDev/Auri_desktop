use crate::domain::HorizontalAlign;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect};

#[derive(Debug, Clone, Copy)]
pub struct MonitorInfo {
    /// Work area: the monitor minus the taskbar and other docked app bars.
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub dpi_scale: f32,
}

impl Default for MonitorInfo {
    fn default() -> Self {
        Self {
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.0,
        }
    }
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

unsafe extern "system" fn enum_monitor_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = (dpi_x as f32 / 96.0).clamp(1.0, 3.0);
        list.push(MonitorInfo {
            left: mi.rcWork.left,
            top: mi.rcWork.top,
            width: mi.rcWork.right - mi.rcWork.left,
            height: mi.rcWork.bottom - mi.rcWork.top,
            dpi_scale: scale,
        });
    }
    BOOL(1)
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list = Vec::new();
    unsafe {
        let ptr = &mut list as *mut Vec<MonitorInfo> as isize;
        let _ = EnumDisplayMonitors(None, None, Some(enum_monitor_proc), LPARAM(ptr));
    }
    if list.is_empty() {
        list.push(MonitorInfo::default());
    }
    list
}

pub fn get_monitor(index: usize) -> (MonitorInfo, usize) {
    let list = enumerate_monitors();
    let count = list.len();
    let clamped = index.min(count.saturating_sub(1));
    (list[clamped], count)
}

/// Top edge of a taskbar currently drawn inside the work area of `mon`.
///
/// Only an auto-hide taskbar does that: Windows reserves no work area for it.
pub fn overlaying_taskbar_top(mon: &MonitorInfo) -> Option<i32> {
    let mut bars = Vec::new();
    unsafe {
        bars.extend(FindWindowW(w!("Shell_TrayWnd"), None));
        let mut prev = HWND::default();
        while let Ok(next) = FindWindowExW(None, prev, w!("Shell_SecondaryTrayWnd"), None) {
            bars.push(next);
            prev = next;
        }
    }
    bars.into_iter().find_map(|hwnd| {
        let mut rc = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rc) }.ok()?;
        bottom_bar_top(mon, &rc)
    })
}

fn bottom_bar_top(mon: &MonitorInfo, bar: &RECT) -> Option<i32> {
    let center_x = (bar.left + bar.right) / 2;
    let horizontal = bar.right - bar.left > bar.bottom - bar.top;
    let on_monitor = center_x >= mon.left && center_x < mon.left + mon.width;
    let lower_half = bar.top > mon.top + mon.height / 2 && bar.top < mon.top + mon.height;
    (horizontal && on_monitor && lower_half).then_some(bar.top)
}

pub fn resolve_island_origin(
    mon: &MonitorInfo,
    align: HorizontalAlign,
    width_px: i32,
    height_px: i32,
    y_gap_px: i32,
) -> (i32, i32) {
    let margin = (18.0 * mon.dpi_scale).round() as i32;
    let x = match align {
        HorizontalAlign::Left | HorizontalAlign::BottomLeft => mon.left + margin,
        HorizontalAlign::Center | HorizontalAlign::BottomCenter | HorizontalAlign::Floating => {
            mon.left + (mon.width - width_px) / 2
        }
        HorizontalAlign::Right | HorizontalAlign::BottomRight => {
            mon.left + mon.width - width_px - margin
        }
    };
    let y = if align.is_floating() {
        mon.top + (mon.height - height_px) / 2
    } else if align.is_bottom() {
        mon.top + mon.height - height_px - y_gap_px
    } else {
        mon.top + y_gap_px
    };
    (x, y)
}

/// Finds the monitor whose work area contains `(cx, cy)`, or the nearest one if off-screen.
pub fn monitor_for_point(
    monitors: &[MonitorInfo],
    fallback: &MonitorInfo,
    cx: i32,
    cy: i32,
) -> MonitorInfo {
    if let Some(m) = monitors.iter().find(|m| {
        cx >= m.left && cx < m.left + m.width && cy >= m.top && cy < m.top + m.height
    }) {
        return *m;
    }
    monitors
        .iter()
        .copied()
        .min_by_key(|m| {
            let nx = cx.clamp(m.left, m.left + m.width);
            let ny = cy.clamp(m.top, m.top + m.height);
            let dx = (cx - nx) as i64;
            let dy = (cy - ny) as i64;
            dx * dx + dy * dy
        })
        .unwrap_or(*fallback)
}

/// Resolves the top-left `(x, y)` and active monitor for a floating island centered at `center`,
/// clamping inside that monitor's work area so the window never clips off-screen.
pub fn resolve_floating_origin(
    monitors: &[MonitorInfo],
    fallback: &MonitorInfo,
    center: Option<(i32, i32)>,
    width_px: i32,
    height_px: i32,
) -> ((i32, i32), MonitorInfo) {
    let (cx, cy) = center.unwrap_or((
        fallback.left + fallback.width / 2,
        fallback.top + fallback.height / 2,
    ));
    let mon = monitor_for_point(monitors, fallback, cx, cy);
    let max_x = (mon.left + mon.width - width_px).max(mon.left);
    let max_y = (mon.top + mon.height - height_px).max(mon.top);
    let x = (cx - width_px / 2).clamp(mon.left, max_x);
    let y = (cy - height_px / 2).clamp(mon.top, max_y);
    ((x, y), mon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_island_grows_upward_from_the_work_area_edge() {
        // 1080p with a 48 px taskbar: work area ends at y = 1032.
        let mon = MonitorInfo { height: 1032, ..Default::default() };
        let at = |h, gap| resolve_island_origin(&mon, HorizontalAlign::BottomCenter, 400, h, gap).1;
        assert_eq!(at(44, 6) + 44, 1026);
        assert_eq!(at(195, 0) + 195, 1032);
    }

    #[test]
    fn only_a_taskbar_inside_the_work_area_raises_the_island() {
        let mon = MonitorInfo::default();
        let bar = |top| RECT { left: 0, top, right: 1920, bottom: top + 60 };
        // Auto-hide taskbar, shown and then slid away.
        assert_eq!(bottom_bar_top(&mon, &bar(1020)), Some(1020));
        assert_eq!(bottom_bar_top(&mon, &bar(1078)), Some(1078));
        // Docked at the top, or on a monitor below this one.
        assert_eq!(bottom_bar_top(&mon, &bar(0)), None);
        assert_eq!(bottom_bar_top(&mon, &bar(2100)), None);
    }

    #[test]
    fn floating_origin_centers_and_clamps_to_monitor_work_area() {
        let m1 = MonitorInfo {
            left: 0,
            top: 0,
            width: 1920,
            height: 1040,
            dpi_scale: 1.0,
        };
        let m2 = MonitorInfo {
            left: 1920,
            top: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.5,
        };
        let mons = [m1, m2];

        let ((x, y), mon) = resolve_floating_origin(&mons, &m1, None, 400, 100);
        assert_eq!((x, y), (760, 470));
        assert_eq!(mon.dpi_scale, 1.0);

        let ((x, y), _) = resolve_floating_origin(&mons, &m1, Some((50, 20)), 400, 100);
        assert_eq!((x, y), (0, 0));

        let ((x, y), mon) = resolve_floating_origin(&mons, &m1, Some((2500, 500)), 400, 100);
        assert_eq!((x, y), (2300, 450));
        assert_eq!(mon.dpi_scale, 1.5);

        let ((x, y), _) = resolve_floating_origin(&[m1], &m1, Some((3000, 500)), 400, 100);
        assert_eq!((x, y), (1520, 450));
    }
}
