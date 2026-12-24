//! Everything the user reads, in English and Turkish.

use crate::event::{Culprit, Event, Kind};
use crate::trust::{Place, Signature, Trust};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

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
    Period: "Last minute, alerts for a day", "Son bir dakika, uyarılar bir gün kalır";
    History: "History", "Geçmiş";
    HistoryPeriod: "Last 30 days, only on this PC", "Son 30 gün, yalnızca bu bilgisayarda";
    Back: "Back", "Geri";
    Console: "Flashed a black window", "Siyah pencere açıp kapattı";
    Sound: "Made a sound", "Ses çıkardı";
    Focus: "Jumped to the front", "Kendiliğinden öne geçti";
    Microphone: "Turned on the microphone", "Mikrofonu açtı";
    Camera: "Turned on the camera", "Kamerayı açtı";
    Startup: "Was added to Windows startup", "Windows başlangıcına eklendi";
    Internet: "First time on the internet", "İlk kez internete bağlandı";
    AboutConsole: "Programs often do small jobs in such a window. Usually harmless if you know the program.", "Programlar küçük işlerini çoğu zaman böyle bir pencerede yapar. Programı tanıyorsan genelde zararsızdır.";
    AboutSound: "This program started playing sound.", "Bu program ses çalmaya başladı.";
    AboutFocus: "Its window came to the front although you did not click, press Enter or switch.", "Sen tıklamadan, Enter'a basmadan veya geçiş yapmadan penceresi öne geldi.";
    AboutDevice: "Normal during a call or recording. If you did not start one, take a closer look.", "Görüşme veya kayıt sırasında normaldir. Sen başlatmadıysan daha yakından bak.";
    AboutStartup: "It will now run every time you sign in. Normal after installing something. You can switch it off in Task Manager.", "Artık her oturum açtığında çalışacak. Yeni bir şey kurduysan normaldir. Görev Yöneticisi'nden kapatabilirsin.";
    AboutInternet: "It has not been online before while this was watching. Most programs do this for updates.", "Bu araç izlerken daha önce internete bağlanmamıştı. Çoğu program bunu güncelleme için yapar.";
    AboutOdd: "If you do not know this program, press Search VirusTotal.", "Bu programı tanımıyorsan VirusTotal'da ara düğmesine bas.";
    Signed: "Signed by", "İmzalı:";
    Unsigned: "Not signed", "İmzasız";
    Unconfirmed: "Signature could not be checked", "İmzası doğrulanamadı";
    Altered: "Changed after it was signed", "İmzalandıktan sonra değiştirilmiş";
    FromTemp: ", runs from a temporary folder", ", geçici klasörden çalışıyor";
    FromDownloads: ", runs from Downloads", ", İndirilenler klasöründen çalışıyor";
    Task: "scheduled task", "zamanlanmış görev";
    SystemSound: "Windows notification sound", "Windows bildirim sesi";
    Unknown: "Not found", "Bulunamadı";
    Now: "now", "şimdi";
    Ago: "s ago", "sn önce";
    MinutesAgo: "min ago", "dk önce";
    HoursAgo: "h ago", "sa önce";
    Empty: "Nothing unusual right now.", "Şu an sıra dışı bir şey yok.";
    EmptyHint: "Black windows, sounds, microphone and camera use, new startup programs and programs that are new to the internet show up here.", "Siyah pencereler, sesler, mikrofon ve kamera kullanımı, başlangıca eklenen ve internete ilk kez bağlanan programlar burada görünür.";
    HistoryOff: "History is off.", "Geçmiş kapalı.";
    HistoryOffHint: "If you turn it on, times and program names are kept on this PC for 30 days. Others who use your account could read them.", "Açarsan saatler ve program adları 30 gün bu bilgisayarda saklanır. Hesabını kullanan başkaları da bunları okuyabilir.";
    HistoryEmpty: "Nothing recorded yet.", "Henüz kayıt yok.";
    HistoryEmptyHint: "Events appear here about a minute after they happen.", "Olaylar yaklaşık bir dakika sonra buraya düşer.";
    TurnOn: "Turn on history", "Geçmişi aç";
    Copy: "Copy", "Kopyala";
    Copied: "Copied", "Kopyalandı";
    OpenFolder: "Open file location", "Dosya konumunu aç";
    OpenTasks: "Open Task Scheduler", "Görev Zamanlayıcı'yı aç";
    Search: "Search VirusTotal", "VirusTotal'da ara";
    MenuHistory: "Keep history", "Geçmişi kaydet";
    MenuDelete: "Delete history…", "Geçmişi sil…";
    AskDelete: "Delete the whole history? This cannot be undone.", "Bütün geçmiş silinsin mi? Bu geri alınamaz.";
    MenuOpen: "What was that?", "Az önce ne oldu?";
    MenuShortcut: "Shortcut", "Kısayol";
    MenuNoShortcut: "None", "Yok";
    MenuStartup: "Start with Windows", "Windows ile başlat";
    MenuAbout: "About", "Hakkında";
    MenuQuit: "Quit", "Çıkış";
    Welcome: "Watching. When something odd happens, press", "İzliyorum. Tuhaf bir şey olunca şu tuşlara bas:";
    ShortcutTaken: "This shortcut is used by another program. Right-click the icon to pick a different one:", "Bu kısayolu başka bir program kullanıyor. Başka bir tane seçmek için simgeye sağ tıkla:";
    About: "Shows which program flashed a window, made a sound, jumped to the front, used the microphone or camera, was added to Windows startup or is new to the internet.\n\nIt is not an antivirus. It shows what it sees and does not judge.\n\nKeys, window titles, audio and internet addresses are never recorded. Nothing is sent unless you press Search VirusTotal, which sends only the file's fingerprint.", "Hangi programın pencere açıp kapattığını, ses çıkardığını, öne geçtiğini, mikrofonu veya kamerayı kullandığını, Windows başlangıcına eklendiğini ya da internete ilk kez bağlandığını gösterir.\n\nAntivirüs değildir. Gördüğünü gösterir, hüküm vermez.\n\nTuşlar, pencere başlıkları, ses içeriği ve internet adresleri asla tutulmaz. Sen VirusTotal'da ara düğmesine basmadıkça hiçbir şey gönderilmez; basınca da yalnızca dosyanın parmak izi gider.";
}

pub fn what(lang: Lang, kind: Kind) -> &'static str {
    t(
        lang,
        match kind {
            Kind::Console => Key::Console,
            Kind::Sound => Key::Sound,
            Kind::Focus => Key::Focus,
            Kind::Microphone => Key::Microphone,
            Kind::Camera => Key::Camera,
            Kind::Startup => Key::Startup,
            Kind::Internet => Key::Internet,
        },
    )
}

/// What the event means, in a sentence.
pub fn about(lang: Lang, kind: Kind) -> &'static str {
    t(
        lang,
        match kind {
            Kind::Console => Key::AboutConsole,
            Kind::Sound => Key::AboutSound,
            Kind::Focus => Key::AboutFocus,
            Kind::Microphone | Kind::Camera => Key::AboutDevice,
            Kind::Startup => Key::AboutStartup,
            Kind::Internet => Key::AboutInternet,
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
        s @ ..60 => format!("{s} {}", t(lang, Key::Ago)),
        s @ ..3600 => format!("{} {}", s / 60, t(lang, Key::MinutesAgo)),
        s => format!("{} {}", s / 3600, t(lang, Key::HoursAgo)),
    }
}

/// What is known about the file, and whether it deserves a warning colour.
pub fn trust(lang: Lang, v: &Trust) -> (String, bool) {
    let mut s = match &v.signature {
        Signature::Signed(who) => format!("{} {who}", t(lang, Key::Signed)),
        Signature::Unsigned => t(lang, Key::Unsigned).into(),
        Signature::Unconfirmed => t(lang, Key::Unconfirmed).into(),
        Signature::Altered => t(lang, Key::Altered).into(),
    };
    s += match v.place {
        Some(Place::Temp) => t(lang, Key::FromTemp),
        Some(Place::Downloads) => t(lang, Key::FromDownloads),
        None => "",
    };
    (s, v.is_odd())
}

fn local(time: SystemTime) -> SYSTEMTIME {
    let ticks = time.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100) + crate::process::EPOCH_GAP;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut out);
    }
    out
}

/// "14:05" today, "23 Dec 14:05" before.
pub fn clock(lang: Lang, time: SystemTime, now: SystemTime) -> String {
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const TR: [&str; 12] = ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"];
    let (a, b) = (local(time), local(now));
    let hour = format!("{:02}:{:02}", a.wHour, a.wMinute);
    if (a.wYear, a.wMonth, a.wDay) == (b.wYear, b.wMonth, b.wDay) {
        return hour;
    }
    let months = if lang == Lang::Tr { TR } else { EN };
    format!("{} {} {hour}", a.wDay, months[(a.wMonth as usize).clamp(1, 12) - 1])
}

/// One line for the clipboard. Holds file names only: folders can contain the user's name.
/// `past`: from the history, so with the time instead of "3 s ago".
pub fn summary(lang: Lang, e: &Event, now: Instant, past: bool) -> String {
    let mut s = format!("{}: {}", what(lang, e.kind), who(lang, &e.culprit));
    if e.count > 1 {
        s += &format!(" ×{}", e.count);
    }
    let time = if past { clock(lang, e.time, SystemTime::now()) } else { when(lang, now.saturating_duration_since(e.until)) };
    s += &format!(" ({time})");
    if !e.chain.is_empty() {
        s += &format!("\r\n    {}", e.chain.join(" → "));
    }
    if let Some(v) = &e.trust {
        s += &format!("\r\n    {}", trust(lang, v).0);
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
        let mut e = Event::new(Kind::Console, 1, culprit, vec!["updater.exe".into(), "cmd.exe".into()]);
        (e.at, e.until, e.count) = (at, at, 2);
        e.trust = Some(Trust { signature: Signature::Unsigned, place: Some(Place::Temp) });
        let s = summary(Lang::En, &e, at + Duration::from_secs(3), false);
        let want =
            "Flashed a black window: Updater ×2 (3 s ago)\r\n    updater.exe → cmd.exe\r\n    Not signed, runs from a temporary folder";
        assert_eq!(s, want);
    }

    #[test]
    fn ages_are_readable() {
        let w = |s| when(Lang::En, Duration::from_secs(s));
        assert_eq!([w(0), w(59), w(60), w(3599), w(3600)], ["now", "59 s ago", "1 min ago", "59 min ago", "1 h ago"]);
    }

    #[test]
    fn the_date_appears_only_when_it_is_not_today() {
        let now = SystemTime::now();
        assert_eq!(clock(Lang::En, now, now).len(), 5);
        assert!(clock(Lang::Tr, now - Duration::from_secs(3 * 86400), now).len() > 5);
    }
}
