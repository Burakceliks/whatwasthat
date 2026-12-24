//! Notices programs that use the microphone or camera, from the same record that
//! Windows shows under Settings > Privacy.

use crate::event::{Culprit, Event, Kind};
use crate::registry::Key;
use crate::watch::{Shared, display_name};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Use {
    start: u64,
    /// Zero while the device is in use.
    stop: u64,
}

/// Program (a path, or the name of a Store app) and its last use.
fn read(device: &Key) -> Vec<(String, Use)> {
    let one = |k: Key| Some(Use { start: k.number("LastUsedTimeStart")?, stop: k.number("LastUsedTimeStop")? });
    let store = device.subs().into_iter().filter(|n| n != "NonPackaged").filter_map(|n| Some((n.clone(), one(device.sub(&n)?)?)));
    let mut out: Vec<_> = store.collect();
    if let Some(desktop) = device.sub("NonPackaged") {
        // Windows writes the path with # in place of \.
        out.extend(desktop.subs().into_iter().filter_map(|n| Some((n.replace('#', "\\"), one(desktop.sub(&n)?)?))));
    }
    out
}

/// "Microsoft.WindowsCamera_8wekyb3d8bbwe" becomes "WindowsCamera".
fn store_name(id: &str) -> &str {
    let name = id.split('_').next().unwrap_or(id);
    name.rsplit('.').next().unwrap_or(name)
}

fn culprit(program: &str) -> (Culprit, Vec<String>) {
    if program.contains('\\') {
        let file = program.rsplit('\\').next().unwrap_or(program).to_owned();
        (Culprit::App { name: display_name(program).unwrap_or_else(|| file.clone()), path: Some(program.to_owned()) }, vec![file])
    } else {
        (Culprit::App { name: store_name(program).to_owned(), path: None }, Vec::new())
    }
}

/// Did a new use begin between two readings?
fn is_new(before: Option<&Use>, now: &Use) -> bool {
    now.start != 0 && before.is_none_or(|b| b.start != now.start)
}

fn watch(shared: &Shared, kind: Kind, store: &str) -> Option<()> {
    let key = Key::open(HKEY_CURRENT_USER, store)?;
    let changed = unsafe { CreateEventW(None, false, false, None) }.ok()?;
    // Ask for the signal before reading, so that nothing slips in between.
    key.signal(changed).then_some(())?;
    let mut last: HashMap<String, Use> = read(&key).into_iter().collect();
    let mut using: HashMap<String, Culprit> = HashMap::new();
    loop {
        let wait = if using.is_empty() { INFINITE } else { 1000 };
        let signalled = unsafe { WaitForSingleObject(changed, wait) }.0 == 0;
        if signalled {
            key.signal(changed).then_some(())?;
            for (program, now) in read(&key) {
                if is_new(last.get(&program), &now) {
                    let (who, chain) = culprit(&program);
                    shared.announce(Event::new(kind, 0, who.clone(), chain));
                    using.insert(program.clone(), who);
                }
                if now.stop != 0 {
                    using.remove(&program);
                }
                last.insert(program, now);
            }
        }
        let mut log = shared.log.lock().unwrap();
        for who in using.values() {
            log.still_using(kind, who, Instant::now());
        }
    }
}

pub fn start(shared: Arc<Shared>) {
    for (kind, device) in [(Kind::Microphone, "microphone"), (Kind::Camera, "webcam")] {
        let shared = shared.clone();
        std::thread::spawn(move || {
            loop {
                // Ends only if the record is missing. It may appear later.
                let _ = watch(&shared, kind, &format!("{STORE}\\{device}"));
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_start_counts() {
        let u = |start, stop| Use { start, stop };
        assert!(is_new(None, &u(5, 0)));
        assert!(is_new(Some(&u(5, 6)), &u(9, 0)));
        assert!(is_new(Some(&u(5, 6)), &u(9, 10)), "short uses count too");
        assert!(!is_new(Some(&u(5, 0)), &u(5, 6)), "stopping is not a new use");
        assert!(!is_new(None, &u(0, 0)));
    }

    #[test]
    fn a_recording_is_listed_from_start_to_stop() {
        use std::time::Duration;
        use windows::Win32::System::Registry::*;
        use windows::core::HSTRING;
        // The same layout as Windows uses, but in a place of our own. No microphone is touched.
        let root = r"Software\whatwasthat-test-devices";
        let program = HSTRING::from(format!(r"{root}\NonPackaged\C:#nope#rec.exe"));
        let set = |name: &str, v: u64| unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, &program, &HSTRING::from(name), REG_QWORD.0, Some((&raw const v).cast()), 8)
        };
        assert!(set("LastUsedTimeStart", 5).is_ok() && set("LastUsedTimeStop", 6).is_ok());
        let (shared, news) = crate::watch::for_test();
        let s = shared.clone();
        std::thread::spawn(move || watch(&s, Kind::Microphone, root));
        std::thread::sleep(Duration::from_millis(300));
        assert!(news().is_empty(), "an old use is not news");
        let _ = (set("LastUsedTimeStop", 0), set("LastUsedTimeStart", 9));
        std::thread::sleep(Duration::from_millis(300));
        let found = news();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].kind, found[0].chain.as_slice()), (Kind::Microphone, &["rec.exe".to_owned()][..]));
        shared.log.lock().unwrap().push(found[0].clone());
        std::thread::sleep(Duration::from_millis(1500));
        let until = |s: &Shared| s.log.lock().unwrap().recent(Instant::now())[0].until;
        assert!(until(&shared) > found[0].at + Duration::from_secs(1), "still recording");
        let _ = set("LastUsedTimeStop", 12);
        std::thread::sleep(Duration::from_millis(300));
        let stopped = until(&shared);
        std::thread::sleep(Duration::from_millis(1300));
        assert_eq!(until(&shared), stopped, "no longer recording");
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root)) };
        assert!(news().is_empty());
    }

    #[test]
    fn names_people_can_read() {
        assert_eq!(store_name("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "WindowsCamera");
        let (who, chain) = culprit(r"C:\nope\rec.exe");
        assert_eq!(who, Culprit::App { name: "rec.exe".into(), path: Some(r"C:\nope\rec.exe".into()) });
        assert_eq!(chain, ["rec.exe"]);
    }
}
