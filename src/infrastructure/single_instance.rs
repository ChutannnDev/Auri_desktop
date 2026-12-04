use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    pub fn acquire(name: &str) -> Option<Self> {
        let wname: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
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

        let second = SingleInstanceGuard::acquire(&name);
        assert!(second.is_none());

        drop(first);
        let third = SingleInstanceGuard::acquire(&name);
        assert!(third.is_some());
    }
}
