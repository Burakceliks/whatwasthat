//! Reading registry keys that change while we watch.

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR};

pub struct Key(HKEY);
// A registry handle may be used from any thread.
unsafe impl Send for Key {}

impl Key {
    pub fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = HKEY::default();
        let r = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) };
        (r == ERROR_SUCCESS).then_some(Self(key))
    }

    pub fn sub(&self, name: &str) -> Option<Self> {
        Self::open(self.0, name)
    }

    pub fn subs(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 260];
        for i in 0.. {
            let mut len = buf.len() as u32;
            if unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }

    /// Names and contents of all text values.
    pub fn texts(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut name = vec![0u16; 16384];
        let mut data = vec![0u16; 32768];
        for i in 0.. {
            let (mut n, mut size, mut kind) = (name.len() as u32, data.len() as u32 * 2, 0);
            let r = unsafe {
                RegEnumValueW(
                    self.0,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut n,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            if r != ERROR_SUCCESS {
                break;
            }
            if kind == REG_SZ.0 || kind == REG_EXPAND_SZ.0 {
                let text = String::from_utf16_lossy(&data[..size as usize / 2]);
                out.push((String::from_utf16_lossy(&name[..n as usize]), text.trim_end_matches('\0').to_owned()));
            }
        }
        out
    }

    pub fn number(&self, name: &str) -> Option<u64> {
        let (mut v, mut len) = (0u64, 8u32);
        let r =
            unsafe { RegGetValueW(self.0, None, &HSTRING::from(name), RRF_RT_REG_QWORD, None, Some((&raw mut v).cast()), Some(&mut len)) };
        (r == ERROR_SUCCESS).then_some(v)
    }

    /// Signals `event` once when anything below this key changes.
    pub fn signal(&self, event: HANDLE) -> bool {
        let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        unsafe { RegNotifyChangeKeyValue(self.0, true, what, Some(event), true) == ERROR_SUCCESS }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
