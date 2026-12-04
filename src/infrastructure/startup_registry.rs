use crate::domain::StartupPort;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "Auri";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct RegistryStartupAdapter;

impl RegistryStartupAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl StartupPort for RegistryStartupAdapter {
    fn set_run_at_login(&self, enabled: bool) -> Result<(), String> {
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
            let res = if enabled {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("Failed to resolve current_exe: {e}"))?;
                let quoted = format!("\"{}\"", exe.display());
                let wval = wide(&quoted);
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
            res
        }
    }
}
