//! Read-only check against this computer's own tasks. Prints counts, never task names.
use std::time::{Duration, Instant, SystemTime};
use whatwasthat::tasks;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

fn main() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let t = Instant::now();
    let all = tasks::read_all().unwrap();
    println!("programs run by tasks: {}, read in {} ms", all.len(), t.elapsed().as_millis());
    let day = SystemTime::now() - Duration::from_secs(86400);
    let recent: Vec<_> = all.iter().filter(|r| r.last_run > day).collect();
    let right = recent.iter().filter(|r| tasks::pick(&all, &r.exe, r.last_run) == Some(&r.name)).count();
    println!("ran in last 24 h: {}, uniquely named: {right}", recent.len());
    let future = all.iter().filter(|r| r.last_run > SystemTime::now()).count();
    println!("last run in the future (time zone bug if > 0): {future}");
}
