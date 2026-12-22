use crate::domain::{MediaSessionPort, SettingsPort, StartupMode, StartupPort};
use crate::infrastructure::settings_store::JsonSettingsStore;
use crate::infrastructure::single_instance::{
    NamedStopEvent, SingleInstanceGuard, MAIN_INSTANCE_MUTEX, WATCHER_INSTANCE_MUTEX,
    WATCHER_STOP_EVENT,
};
use crate::infrastructure::smtc_adapter::WindowsSmtcAdapter;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "Auri";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const WATCH_ARG: &str = "--watch";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct RegistryStartupAdapter;

impl RegistryStartupAdapter {
    pub fn new() -> Self {
        Self
    }
}

fn format_run_command(exe: &str, mode: StartupMode) -> Option<String> {
    match mode {
        StartupMode::Off => None,
        StartupMode::AtLogin => Some(format!("\"{exe}\"")),
        StartupMode::WhenMediaPlays => Some(format!("\"{exe}\" {WATCH_ARG}")),
    }
}

pub fn ensure_watcher_running() {
    if SingleInstanceGuard::is_running(WATCHER_INSTANCE_MUTEX) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .arg(WATCH_ARG)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

pub fn stop_watcher() {
    NamedStopEvent::signal(WATCHER_STOP_EVENT);
}

fn is_spotify_window_open() -> bool {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        if let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                proc_handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(proc_handle);
            if ok && len > 0 {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                if path
                    .rsplit(['\\', '/'])
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case("spotify.exe"))
                {
                    *(lparam.0 as *mut bool) = true;
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }

    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut found as *mut bool as isize));
    }
    found
}

#[derive(Debug)]
struct WatcherTrigger {
    armed_spotify: bool,
    armed_playback: bool,
}

impl WatcherTrigger {
    fn new() -> Self {
        Self {
            armed_spotify: true,
            armed_playback: true,
        }
    }

    fn poll(&mut self, auri_running: bool, spotify_open: bool, media_playing: bool) -> bool {
        if auri_running {
            self.armed_spotify = !spotify_open;
            self.armed_playback = !media_playing;
            return false;
        }

        let fire_spotify = spotify_open && self.armed_spotify;
        let fire_playback = media_playing && self.armed_playback;

        if !spotify_open {
            self.armed_spotify = true;
        }
        if !media_playing {
            self.armed_playback = true;
        }

        if fire_spotify || fire_playback {
            if spotify_open {
                self.armed_spotify = false;
            }
            if media_playing {
                self.armed_playback = false;
            }
            true
        } else {
            false
        }
    }
}

/// Headless background watcher for `StartupMode::WhenMediaPlays`.
/// Runs with no window or tray icon, and launches Auri whenever Spotify opens or media starts
/// playing while Auri is not running.
pub fn run_media_watcher() {
    let Some(_guard) = SingleInstanceGuard::acquire(WATCHER_INSTANCE_MUTEX) else {
        return;
    };
    let Some(stop_event) = NamedStopEvent::create_reset(WATCHER_STOP_EVENT) else {
        return;
    };

    let settings_store = JsonSettingsStore::new();
    let smtc = WindowsSmtcAdapter::new();
    let mut trigger = WatcherTrigger::new();

    loop {
        let settings = settings_store.load();
        if settings.startup_mode != StartupMode::WhenMediaPlays {
            break;
        }

        let auri_running = SingleInstanceGuard::is_running(MAIN_INSTANCE_MUTEX);
        let spotify_open = is_spotify_window_open();
        let media_playing = smtc
            .read_current_media(settings.media_source)
            .ok()
            .flatten()
            .is_some_and(|m| m.is_playing);

        if trigger.poll(auri_running, spotify_open, media_playing) {
            if let Ok(exe) = std::env::current_exe() {
                let _ = Command::new(exe).spawn();
            }
        }

        if stop_event.wait_stopped(1200) {
            break;
        }
    }
}

impl StartupPort for RegistryStartupAdapter {
    fn set_startup_mode(&self, mode: StartupMode) -> Result<(), String> {
        unsafe {
            let subkey = wide(RUN_SUBKEY);
            let mut hkey = HKEY::default();
            let open_res = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            );
            if open_res.is_err() {
                return Err(format!("RegOpenKeyExW failed: {:?}", open_res));
            }

            let val_name = wide(VALUE_NAME);
            let res = if mode.runs_at_login() {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("Failed to resolve current_exe: {e}"))?;
                let cmd = format_run_command(&exe.display().to_string(), mode)
                    .unwrap_or_default();
                let wval = wide(&cmd);
                let byte_slice = std::slice::from_raw_parts(
                    wval.as_ptr() as *const u8,
                    wval.len() * std::mem::size_of::<u16>(),
                );
                let set_res = RegSetValueExW(
                    hkey,
                    PCWSTR(val_name.as_ptr()),
                    0,
                    REG_SZ,
                    Some(byte_slice),
                );
                if set_res.is_err() {
                    Err(format!("RegSetValueExW failed: {:?}", set_res))
                } else {
                    Ok(())
                }
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
                Ok(())
            };

            let _ = RegCloseKey(hkey);

            if res.is_ok() {
                if mode == StartupMode::WhenMediaPlays {
                    ensure_watcher_running();
                } else {
                    stop_watcher();
                }
            }
            res
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_run_command_per_startup_mode() {
        assert_eq!(format_run_command("C:\\Auri\\auri.exe", StartupMode::Off), None);
        assert_eq!(
            format_run_command("C:\\Auri\\auri.exe", StartupMode::AtLogin).as_deref(),
            Some("\"C:\\Auri\\auri.exe\"")
        );
        assert_eq!(
            format_run_command("C:\\Auri\\auri.exe", StartupMode::WhenMediaPlays).as_deref(),
            Some("\"C:\\Auri\\auri.exe\" --watch")
        );
    }

    #[test]
    fn watcher_launches_on_spotify_or_playback_and_rearms_after_close() {
        let mut t = WatcherTrigger::new();
        // Idle at login
        assert!(!t.poll(false, false, false));
        // Spotify launches -> launch Auri
        assert!(t.poll(false, true, false));
        // Auri is now running with Spotify playing
        assert!(!t.poll(true, true, true));
        // User closes Auri while Spotify is still playing -> don't immediately respawn
        assert!(!t.poll(false, true, true));
        // Playback pauses, then resumes -> relaunch Auri
        assert!(!t.poll(false, true, false));
        assert!(t.poll(false, true, true));
        // User closes Auri and closes Spotify, then reopens Spotify -> relaunch Auri
        assert!(!t.poll(true, true, false));
        assert!(!t.poll(false, false, false));
        assert!(t.poll(false, true, false));
    }
}
