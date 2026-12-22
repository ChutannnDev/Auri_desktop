use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenMutexW, ResetEvent, SetEvent, WaitForSingleObject,
    SYNCHRONIZATION_ACCESS_RIGHTS,
};

pub const MAIN_INSTANCE_MUTEX: &str = "Local\\Auri_SingleInstance_Mutex_v1";
pub const WATCHER_INSTANCE_MUTEX: &str = "Local\\Auri_Watcher_Mutex_v1";
pub const WATCHER_STOP_EVENT: &str = "Local\\Auri_Watcher_Stop_v1";

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    pub fn acquire(name: &str) -> Option<Self> {
        let wname = wide(name);
        unsafe {
            let Ok(handle) = CreateMutexW(None, false, PCWSTR(wname.as_ptr())) else {
                return None;
            };
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }

    pub fn is_running(name: &str) -> bool {
        let wname = wide(name);
        unsafe {
            // SYNCHRONIZE (0x00100000) is enough to probe whether a named mutex exists.
            match OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000), false, PCWSTR(wname.as_ptr())) {
                Ok(handle) => {
                    let _ = CloseHandle(handle);
                    true
                }
                Err(_) => false,
            }
        }
    }
}

pub struct NamedStopEvent {
    handle: HANDLE,
}

impl NamedStopEvent {
    pub fn create_reset(name: &str) -> Option<Self> {
        let wname = wide(name);
        unsafe {
            let Ok(handle) = CreateEventW(None, true, false, PCWSTR(wname.as_ptr())) else {
                return None;
            };
            let _ = ResetEvent(handle);
            Some(Self { handle })
        }
    }

    /// Waits up to `timeout_ms`; returns `true` if the stop event was signaled.
    pub fn wait_stopped(&self, timeout_ms: u32) -> bool {
        unsafe { WaitForSingleObject(self.handle, timeout_ms) == WAIT_OBJECT_0 }
    }

    pub fn signal(name: &str) {
        let wname = wide(name);
        unsafe {
            if let Ok(handle) = CreateEventW(None, true, false, PCWSTR(wname.as_ptr())) {
                let _ = SetEvent(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

impl Drop for NamedStopEvent {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_invalid() {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_invalid() {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_single_instance_mutex() {
        let name = format!(
            "Local\\Spotybuds_TestMutex_{}",
            std::process::id()
        );
        let first = SingleInstanceGuard::acquire(&name);
        assert!(first.is_some());
        assert!(SingleInstanceGuard::is_running(&name));

        let second = SingleInstanceGuard::acquire(&name);
        assert!(second.is_none());

        drop(first);
        assert!(!SingleInstanceGuard::is_running(&name));
        let third = SingleInstanceGuard::acquire(&name);
        assert!(third.is_some());
    }
}
