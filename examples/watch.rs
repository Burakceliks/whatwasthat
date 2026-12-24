//! Prints what the engine sees, one line per event. Usage: watch <seconds> <output.tsv>
use std::io::Write;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use whatwasthat::watch;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let shared = watch::start();
    let (begin, epoch) = (Instant::now(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap());
    let end = begin + Duration::from_secs(a[1].parse().unwrap());
    // Events live for a minute, so collect them as they come.
    let mut all = std::collections::HashMap::new();
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(500));
        for e in shared.log.lock().unwrap().recent(Instant::now()) {
            all.insert(format!("{:?} {:?} {:?}", e.kind, e.culprit, e.chain), e);
        }
    }
    let mut out = std::fs::File::create(&a[2]).unwrap();
    for e in all.values() {
        let at = (epoch + e.at.saturating_duration_since(begin)).as_millis();
        writeln!(out, "{at}\t{:?}\t{}\t{}\t{:?}\t{}", e.kind, e.pid, e.count, e.culprit, e.chain.join(" > ")).unwrap();
    }
}
