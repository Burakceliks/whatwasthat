//! Everything the user reads, in English and Turkish.

use crate::event::{Culprit, Event, Kind};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Tr,
}

macro_rules! texts {
    ($($key:ident: $en:literal, $tr:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Key { $($key),* }
        pub const ALL: &[Key] = &[$(Key::$key),*];
        pub fn t(lang: Lang, key: Key) -> &'static str {
            match (lang, key) { $((Lang::En, Key::$key) => $en, (Lang::Tr, Key::$key) => $tr),* }
        }
    };
}

texts! {
    Title: "What was that?", "Az önce ne oldu?";
    Period: "last 60 seconds", "son 60 saniye";
    Console: "Flashed a black window", "Siyah pencere açıp kapattı";
    Sound: "Made a sound", "Ses çıkardı";
    Focus: "Jumped to the front", "Kendiliğinden öne geçti";
    Task: "scheduled task", "zamanlanmış görev";
    SystemSound: "Windows notification sound", "Windows bildirim sesi";
    Unknown: "Not found", "Bulunamadı";
    Now: "now", "şimdi";
    Ago: "s ago", "sn önce";
    Empty: "Nothing unusual in the last 60 seconds.", "Son 60 saniyede sıra dışı bir şey olmadı.";
    EmptyHint: "Black windows, sounds and windows that jump to the front will show up here.", "Siyah pencereler, sesler ve kendiliğinden öne geçen pencereler burada görünür.";
    Copy: "Copy", "Kopyala";
    Copied: "Copied", "Kopyalandı";
    OpenFolder: "Open file location", "Dosya konumunu aç";
    OpenTasks: "Open Task Scheduler", "Görev Zamanlayıcı'yı aç";
    MenuOpen: "What was that?", "Az önce ne oldu?";
    MenuShortcut: "Shortcut", "Kısayol";
    MenuNoShortcut: "None", "Yok";
    MenuStartup: "Start with Windows", "Windows ile başlat";
    MenuAbout: "About", "Hakkında";
    MenuQuit: "Quit", "Çıkış";
    Welcome: "Watching. When something odd happens, press", "İzliyorum. Tuhaf bir şey olunca şu tuşlara bas:";
    ShortcutTaken: "This shortcut is used by another program. Right-click the icon to pick a different one:", "Bu kısayolu başka bir program kullanıyor. Başka bir tane seçmek için simgeye sağ tıkla:";
    About: "Shows which program flashed a window, made a sound or jumped to the front in the last 60 seconds.\n\nNothing is saved or sent. Keys, window titles and audio are never recorded.", "Son 60 saniyede hangi programın pencere açıp kapattığını, ses çıkardığını veya öne geçtiğini gösterir.\n\nHiçbir şey kaydedilmez veya gönderilmez. Tuşlar, pencere başlıkları ve ses içeriği asla tutulmaz.";
}

pub fn what(lang: Lang, kind: Kind) -> &'static str {
    t(
        lang,
        match kind {
            Kind::Console => Key::Console,
            Kind::Sound => Key::Sound,
            Kind::Focus => Key::Focus,
        },
    )
}

pub fn who(lang: Lang, c: &Culprit) -> String {
    match c {
        Culprit::App { name, .. } => name.clone(),
        Culprit::Task { name, .. } => format!("{name} ({})", t(lang, Key::Task)),
        Culprit::SystemSound => t(lang, Key::SystemSound).into(),
        Culprit::Unknown => t(lang, Key::Unknown).into(),
    }
}

pub fn when(lang: Lang, ago: Duration) -> String {
    match ago.as_secs() {
        0 => t(lang, Key::Now).into(),
        s => format!("{s} {}", t(lang, Key::Ago)),
    }
}

/// One line for the clipboard. Holds file names only: folders can contain the user's name.
pub fn summary(lang: Lang, e: &Event, now: Instant) -> String {
    let mut s = format!("{}: {}", what(lang, e.kind), who(lang, &e.culprit));
    if e.count > 1 {
        s += &format!(" ×{}", e.count);
    }
    s += &format!(" ({})", when(lang, now.saturating_duration_since(e.until)));
    if !e.chain.is_empty() {
        s += &format!("\r\n    {}", e.chain.join(" → "));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_translated() {
        for &k in ALL {
            let (en, tr) = (t(Lang::En, k), t(Lang::Tr, k));
            assert!(!en.is_empty() && !tr.is_empty() && en != tr, "{k:?}");
        }
    }

    #[test]
    fn copied_text_has_no_folders() {
        let at = Instant::now();
        let culprit = Culprit::App { name: "Updater".into(), path: Some(r"C:\Users\ayse\updater.exe".into()) };
        let e =
            Event { at, until: at, kind: Kind::Console, pid: 1, culprit, chain: vec!["updater.exe".into(), "cmd.exe".into()], count: 2 };
        let s = summary(Lang::En, &e, at + Duration::from_secs(3));
        assert_eq!(s, "Flashed a black window: Updater ×2 (3 s ago)\r\n    updater.exe → cmd.exe");
    }
}
