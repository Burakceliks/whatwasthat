//! Notices programs that reach the internet for the first time. Looks only at who, never at where to.

use crate::blame::files;
use crate::event::{Culprit, Event, Kind};
use crate::trust::{Signature, Trust};
use crate::watch::Shared;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};

const POLL: Duration = Duration::from_secs(2);

/// Outside this PC and the home or office network?
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            let shared = x == 100 && (64..128).contains(&y);
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_multicast()
                || a.is_broadcast()
                || shared)
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_public(v4.into()),
            None => {
                let first = a.segments()[0];
                !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || first & 0xFE00 == 0xFC00 || first & 0xFFC0 == 0xFE80)
            }
        },
    }
}

/// Reads one table into `buf`. Returns the number of rows.
fn table(buf: &mut Vec<u32>, family: u32) -> usize {
    loop {
        let mut size = buf.len() as u32 * 4;
        match unsafe { GetExtendedTcpTable(Some(buf.as_mut_ptr().cast()), &mut size, false, family, TCP_TABLE_OWNER_PID_ALL, 0) } {
            0 => return buf[0] as usize,
            122 => buf.resize(size as usize / 4 + 1024, 0),
            _ => return 0,
        }
    }
}

/// Processes that talk, or try to talk, to the internet right now.
fn talking(buf: &mut Vec<u32>) -> HashSet<u32> {
    let mut out = HashSet::new();
    let open = |s: u32| s == MIB_TCP_STATE_ESTAB.0 as u32 || s == MIB_TCP_STATE_SYN_SENT.0 as u32;
    let n = table(buf, 2);
    for r in unsafe { std::slice::from_raw_parts(buf.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(), n) } {
        if open(r.dwState) && is_public(Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes()).into()) {
            out.insert(r.dwOwningPid);
        }
    }
    let n = table(buf, 23);
    for r in unsafe { std::slice::from_raw_parts(buf.as_ptr().add(1).cast::<MIB_TCP6ROW_OWNER_PID>(), n) } {
        if open(r.dwState) && is_public(Ipv6Addr::from(r.ucRemoteAddr).into()) {
            out.insert(r.dwOwningPid);
        }
    }
    out
}

/// A signed program stays the same program after an update moves it. An unsigned one is only its path.
fn key(path: &str, trust: Option<&Trust>) -> String {
    let path = path.to_lowercase();
    match trust.map(|t| &t.signature) {
        Some(Signature::Signed(s)) => format!("net\tsigned\t{s}\t{}", path.rsplit('\\').next().unwrap_or(&path)),
        _ => format!("net\tpath\t{path}"),
    }
}

/// The same file, unchanged since last time? Then its signature need not be read again: with large
/// programs that costs seconds of work.
fn stamp(path: &str) -> (String, String) {
    let meta = std::fs::metadata(path).ok();
    let time = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    let file = format!("file\t{}\t", path.to_lowercase());
    let state = format!("{file}{}\t{}", meta.map_or(0, |m| m.len()), time.map_or(0, |t| t.as_nanos()));
    (file, state)
}

/// Worth a line? On the first day only what is odd.
fn is_news(known: bool, learning: bool, trust: Option<&Trust>) -> bool {
    !known && (!learning || trust.is_some_and(Trust::is_odd))
}

pub fn start(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        // Nobody waits for this, so everything else on the PC goes first.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        let mut buf = vec![0u32; 4096];
        let mut done: HashSet<(u32, u64)> = HashSet::new();
        let mut paths: HashSet<String> = HashSet::new();
        loop {
            let now = talking(&mut buf);
            done.retain(|(pid, _)| now.contains(pid));
            for pid in now {
                let chain = shared.chain(pid);
                let Some(p) = chain.first().filter(|p| done.insert((p.pid, p.started))) else { continue };
                let Some(path) = p.path.clone().filter(|_| pid > 4) else { continue };
                if !paths.insert(path.clone()) {
                    continue;
                }
                let (file, state) = stamp(&path);
                if shared.known.lock().unwrap().has(&state) {
                    continue;
                }
                let trust = shared.checker.lock().unwrap().check(&path);
                let key = key(&path, trust.as_ref());
                let mut known = shared.known.lock().unwrap();
                let news = is_news(known.has(&key), known.learning(SystemTime::now()), trust.as_ref());
                known.add([key]);
                known.replace(&file, state);
                drop(known);
                if news {
                    let name = crate::watch::display_name(&path).unwrap_or_else(|| p.name.clone());
                    shared.announce(Event::new(Kind::Internet, pid, Culprit::App { name, path: Some(path) }, files(&chain, 0, false)));
                }
            }
            std::thread::sleep(POLL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_network_is_not_the_internet() {
        for a in [
            "127.0.0.1",
            "192.168.1.5",
            "10.0.0.1",
            "169.254.1.1",
            "100.100.1.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!is_public(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "100.128.0.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_public(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn an_update_is_the_same_program_only_if_signed() {
        let signed = Trust { signature: Signature::Signed("Contoso".into()), place: None };
        let unsigned = Trust { signature: Signature::Unsigned, place: None };
        assert_eq!(key(r"C:\A\1\app.exe", Some(&signed)), key(r"C:\A\2\App.exe", Some(&signed)));
        assert_ne!(key(r"C:\A\1\app.exe", Some(&unsigned)), key(r"C:\A\2\app.exe", Some(&unsigned)));
    }

    #[test]
    fn first_day_shows_only_odd_programs() {
        let signed = Trust { signature: Signature::Signed("Contoso".into()), place: None };
        let unsigned = Trust { signature: Signature::Unsigned, place: None };
        assert!(!is_news(false, true, Some(&signed)));
        assert!(is_news(false, true, Some(&unsigned)));
        assert!(is_news(false, false, Some(&signed)));
        assert!(!is_news(true, false, Some(&unsigned)));
    }

    #[test]
    fn a_real_connection_is_seen() {
        // The table itself must be readable. Whether anything is connected depends on the PC.
        let mut buf = vec![0u32; 16];
        assert!(table(&mut buf, 2) > 0);
        talking(&mut buf);
    }
}
