//! One plain sentence about programs people often meet and rarely know.
//!
//! A file name proves nothing, so this is used only where the file cannot simply be a fake:
//! signed by Microsoft, or in a folder that only administrators can write to.

use crate::text::Lang;
use crate::trust::{Signature, Trust};

const PROGRAMS: &[(&str, &str, &str)] = &[
    (
        "curl.exe",
        "A tool that downloads files. Part of Windows, and also comes with Git.",
        "Dosya indirme aracı. Windows'ta bulunur, Git ile de gelir.",
    ),
    ("git.exe", "Keeps track of changes in program code.", "Program kodundaki değişiklikleri takip eder."),
    (
        "node.exe",
        "Runs JavaScript programs, often for other apps.",
        "Çoğu zaman başka uygulamalar için JavaScript programlarını çalıştırır.",
    ),
    ("python.exe", "Runs Python programs, often for other apps.", "Çoğu zaman başka uygulamalar için Python programlarını çalıştırır."),
    ("java.exe", "Runs Java programs.", "Java programlarını çalıştırır."),
    (
        "cmd.exe",
        "The Windows command prompt. Other programs use it to run commands.",
        "Windows komut istemi. Başka programlar komut çalıştırmak için kullanır.",
    ),
    ("powershell.exe", "Runs scripts for Windows and other programs.", "Windows ve başka programlar için betik çalıştırır."),
    (
        "msrdc.exe",
        "Microsoft Remote Desktop. Also shows the windows of Linux apps (WSL).",
        "Microsoft Uzak Masaüstü. Linux (WSL) uygulamalarının pencerelerini de gösterir.",
    ),
    ("wslhost.exe", "Part of Linux on Windows (WSL).", "Windows'taki Linux'un (WSL) bir parçası."),
    ("svchost.exe", "Runs services of Windows itself.", "Windows'un kendi hizmetlerini çalıştırır."),
    ("rundll32.exe", "A Windows tool that runs parts of other programs.", "Başka programların parçalarını çalıştıran Windows aracı."),
    ("msiexec.exe", "Installs, updates and removes programs.", "Program kurar, günceller ve kaldırır."),
    ("onedrive.exe", "Microsoft's cloud storage. Keeps your files in sync.", "Microsoft'un bulut depolaması. Dosyalarını eşitler."),
    ("onedrivesetup.exe", "Installs and updates OneDrive.", "OneDrive'ı kurar ve günceller."),
    ("microsoftedgeupdate.exe", "Updates Microsoft Edge.", "Microsoft Edge'i günceller."),
    ("googleupdate.exe", "Updates Google Chrome and other Google programs.", "Google Chrome'u ve diğer Google programlarını günceller."),
    (
        "smartscreen.exe",
        "Windows checks downloads and websites for known threats with it.",
        "Windows, indirilenleri ve siteleri bilinen tehditlere karşı bununla denetler.",
    ),
    ("mousocoreworker.exe", "Part of Windows Update.", "Windows Update'in bir parçası."),
    (
        "backgroundtaskhost.exe",
        "Lets Store apps do short work in the background.",
        "Mağaza uygulamalarının arka planda kısa işler yapmasını sağlar.",
    ),
];

/// Needs administrator rights to write to.
fn is_guarded(path: &str) -> bool {
    let path = path.to_lowercase();
    let under = |var: &str| std::env::var(var).is_ok_and(|d| path.starts_with(&format!("{}\\", d.to_lowercase())));
    ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "SystemRoot"].into_iter().any(under) && !path.contains("\\temp\\")
}

pub fn explain(lang: Lang, path: &str, trust: Option<&Trust>) -> Option<&'static str> {
    let trust = trust?;
    let microsoft = matches!(&trust.signature, Signature::Signed(s) if s.starts_with("Microsoft"));
    if trust.place.is_some() || trust.signature == Signature::Altered || !(microsoft || is_guarded(path)) {
        return None;
    }
    let file = path.rsplit('\\').next()?;
    let (_, en, tr) = PROGRAMS.iter().find(|p| p.0.eq_ignore_ascii_case(file))?;
    Some(if lang == Lang::Tr { tr } else { en })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::Place;

    fn t(signer: Option<&str>, place: Option<Place>) -> Trust {
        Trust { signature: signer.map_or(Signature::Unsigned, |s| Signature::Signed(s.into())), place }
    }

    #[test]
    fn known_programs_are_explained() {
        let git = r"C:\Program Files\Git\ucrt64\bin\curl.exe";
        assert!(explain(Lang::En, git, Some(&t(None, None))).unwrap().contains("downloads files"));
        assert!(explain(Lang::Tr, r"C:\Anywhere\CMD.exe", Some(&t(Some("Microsoft Windows"), None))).is_some());
        assert_eq!(explain(Lang::En, r"C:\Program Files\X\x.exe", Some(&t(None, None))), None);
    }

    #[test]
    fn a_familiar_name_does_not_make_a_stranger_harmless() {
        let user = r"C:\Users\a\AppData\Roaming\curl.exe";
        assert_eq!(explain(Lang::En, user, Some(&t(None, None))), None);
        assert_eq!(explain(Lang::En, user, Some(&t(Some("Evil Ltd"), None))), None);
        assert_eq!(explain(Lang::En, r"C:\Program Files Fake\curl.exe", Some(&t(None, None))), None);
        assert_eq!(explain(Lang::En, r"C:\Users\a\Downloads\curl.exe", Some(&t(Some("Microsoft Windows"), Some(Place::Downloads)))), None);
        assert_eq!(explain(Lang::En, r"C:\Windows\Temp\curl.exe", Some(&t(None, None))), None);
        assert_eq!(explain(Lang::En, r"C:\Program Files\Git\curl.exe", None), None);
    }
}
