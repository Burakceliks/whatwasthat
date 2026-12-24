//! What can be said about a program file without judging it: who signed it and where it runs from.
//! Works offline. It never asks the internet about a certificate.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::time::SystemTime;
use windows::Win32::Foundation::{
    HANDLE, HWND, TRUST_E_BAD_DIGEST, TRUST_E_NOSIGNATURE, TRUST_E_PROVIDER_UNKNOWN, TRUST_E_SUBJECT_FORM_UNKNOWN,
};
use windows::Win32::Security::Cryptography::Catalog::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::WinTrust::*;
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    Signed(String),
    Unsigned,
    /// Signed, but this PC cannot confirm it offline.
    Unconfirmed,
    /// The file is not what was signed.
    Altered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Temp,
    Downloads,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trust {
    pub signature: Signature,
    pub place: Option<Place>,
}

impl Trust {
    pub fn is_odd(&self) -> bool {
        !matches!(self.signature, Signature::Signed(_)) || self.place.is_some()
    }
}

pub fn place_of(path: &str) -> Option<Place> {
    let p = path.to_lowercase();
    if p.contains("\\temp\\") || p.contains("\\$recycle.bin\\") {
        Some(Place::Temp)
    } else if p.contains("\\downloads\\") {
        Some(Place::Downloads)
    } else {
        None
    }
}

/// Remembers results, because checking a file takes a while.
#[derive(Default)]
pub struct Checker {
    seen: HashMap<String, (Option<SystemTime>, u64, Trust)>,
}

impl Checker {
    pub fn check(&mut self, path: &str) -> Option<Trust> {
        let meta = std::fs::metadata(path).ok()?;
        let (time, size) = (meta.modified().ok(), meta.len());
        if let Some((t, s, trust)) = self.seen.get(path)
            && (*t, *s) == (time, size)
        {
            return Some(trust.clone());
        }
        let trust = Trust { signature: signature(path)?, place: place_of(path) };
        self.seen.insert(path.to_owned(), (time, size, trust.clone()));
        Some(trust)
    }
}

fn signature(path: &str) -> Option<Signature> {
    let file = File::open(path).ok()?;
    let name = HSTRING::from(path);
    let mut info =
        WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(name.as_ptr()), ..Default::default() };
    let own = verify(WTD_CHOICE_FILE, WINTRUST_DATA_0 { pFile: &mut info });
    // Many parts of Windows carry their signature in a separate catalog.
    Some(if own == Signature::Unsigned { in_catalog(&file, &name).unwrap_or(own) } else { own })
}

fn verify(choice: WINTRUST_DATA_UNION_CHOICE, subject: WINTRUST_DATA_0) -> Signature {
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: choice,
        Anonymous: subject,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe {
        let none = HWND(-1isize as _);
        let result = WinVerifyTrust(none, &mut action, (&raw mut data).cast());
        let answer = match windows::core::HRESULT(result) {
            r if r.is_ok() => signer(data.hWVTStateData).map_or(Signature::Unconfirmed, Signature::Signed),
            TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => Signature::Unsigned,
            TRUST_E_BAD_DIGEST => Signature::Altered,
            _ => Signature::Unconfirmed,
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(none, &mut action, (&raw mut data).cast());
        answer
    }
}

unsafe fn signer(state: HANDLE) -> Option<String> {
    unsafe {
        let data = WTHelperProvDataFromStateData(state);
        let signer = WTHelperGetProvSignerFromChain(data.as_mut()?, 0, false, 0).as_ref()?;
        let cert = signer.pasCertChain.as_ref()?.pCert;
        let mut buf = [0u16; 256];
        let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buf)) as usize;
        (n > 1).then(|| String::from_utf16_lossy(&buf[..n - 1]))
    }
}

fn in_catalog(file: &File, name: &HSTRING) -> Option<Signature> {
    unsafe {
        let handle = HANDLE(file.as_raw_handle());
        let mut admin = 0isize;
        CryptCATAdminAcquireContext2(&mut admin, None, w!("SHA256"), None, None).ok()?;
        let answer = (|| {
            let mut hash = [0u8; 64];
            let mut len = hash.len() as u32;
            CryptCATAdminCalcHashFromFileHandle2(admin, handle, &mut len, Some(hash.as_mut_ptr()), None).ok()?;
            let hash = &mut hash[..len as usize];
            let catalog = CryptCATAdminEnumCatalogFromHash(admin, hash, None, None);
            if catalog == 0 {
                return None;
            }
            let mut place = CATALOG_INFO { cbStruct: size_of::<CATALOG_INFO>() as u32, ..Default::default() };
            let found = CryptCATCatalogInfoFromContext(catalog, &mut place, 0).is_ok();
            let tag = HSTRING::from(hash.iter().map(|b| format!("{b:02X}")).collect::<String>());
            let mut info = WINTRUST_CATALOG_INFO {
                cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
                pcwszCatalogFilePath: PCWSTR(place.wszCatalogFile.as_ptr()),
                pcwszMemberTag: PCWSTR(tag.as_ptr()),
                pcwszMemberFilePath: PCWSTR(name.as_ptr()),
                hMemberFile: handle,
                pbCalculatedFileHash: hash.as_mut_ptr(),
                cbCalculatedFileHash: len,
                hCatAdmin: admin,
                ..Default::default()
            };
            let answer = found.then(|| verify(WTD_CHOICE_CATALOG, WINTRUST_DATA_0 { pCatalog: &mut info }));
            let _ = CryptCATAdminReleaseCatalogContext(admin, catalog, 0);
            answer
        })();
        let _ = CryptCATAdminReleaseContext(admin, 0);
        answer
    }
}

/// The file's SHA-256 in hexadecimal.
pub fn fingerprint(path: &str) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut out = [0u8; 32];
    unsafe {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, None, None, 0).ok().ok()?;
        let mut buf = vec![0u8; 1 << 16];
        let done = loop {
            match file.read(&mut buf) {
                Ok(0) => break BCryptFinishHash(hash, &mut out, 0).is_ok(),
                Ok(n) if BCryptHashData(hash, &buf[..n], 0).is_ok() => {}
                _ => break false,
            }
        };
        let _ = BCryptDestroyHash(hash);
        done.then(|| out.iter().map(|b| format!("{b:02x}")).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(path: &str) -> Trust {
        Checker::default().check(path).unwrap()
    }

    #[test]
    fn windows_files_are_signed_by_microsoft_even_through_a_catalog() {
        for f in [r"C:\Windows\System32\cmd.exe", r"C:\Windows\explorer.exe"] {
            let t = check(f);
            assert!(matches!(&t.signature, Signature::Signed(s) if s.contains("Microsoft")), "{f}: {t:?}");
            assert!(!t.is_odd());
        }
    }

    #[test]
    fn own_test_program_is_unsigned() {
        let me = std::env::current_exe().unwrap();
        assert_eq!(check(me.to_str().unwrap()).signature, Signature::Unsigned);
    }

    #[test]
    fn a_changed_signed_file_is_noticed() {
        let mut bytes = std::fs::read(r"C:\Windows\explorer.exe").unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xFF;
        let copy = std::env::temp_dir().join(format!("wwt-altered-{}.exe", std::process::id()));
        std::fs::write(&copy, bytes).unwrap();
        let t = check(copy.to_str().unwrap());
        std::fs::remove_file(&copy).unwrap();
        assert_eq!(t.signature, Signature::Altered);
    }

    #[test]
    fn places_worth_mentioning() {
        assert_eq!(place_of(r"C:\Users\a\AppData\Local\Temp\x.exe"), Some(Place::Temp));
        assert_eq!(place_of(r"C:\Users\a\Downloads\x.exe"), Some(Place::Downloads));
        assert_eq!(place_of(r"C:\Program Files\Template\x.exe"), None);
    }

    #[test]
    fn fingerprint_is_sha_256() {
        let f = std::env::temp_dir().join(format!("wwt-abc-{}", std::process::id()));
        std::fs::write(&f, "abc").unwrap();
        let h = fingerprint(f.to_str().unwrap());
        std::fs::remove_file(&f).unwrap();
        assert_eq!(h.unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_missing_file_gets_no_verdict() {
        assert_eq!(Checker::default().check(r"C:\nope\nope.exe"), None);
    }
}
