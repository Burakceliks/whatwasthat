//! Produces known events and writes down the truth. Usage: event_driver <truth.tsv> <console|orphan|sound> <times>
//! `orphan`: whoever opened the console ends immediately.
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_SYNC};
use windows::core::PCWSTR;

fn log(file: &str, kind: &str, pid: u32) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file).unwrap();
    writeln!(f, "{t}\t{kind}\t{pid}").unwrap();
}

/// A very quiet 440 Hz tone.
fn tone(ms: u32) -> Vec<u8> {
    let n = 44100 * ms / 1000;
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + n * 2).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend([1, 0, 1, 0]);
    w.extend(44100u32.to_le_bytes());
    w.extend(88200u32.to_le_bytes());
    w.extend([2, 0, 16, 0]);
    w.extend(b"data");
    w.extend((n * 2).to_le_bytes());
    for i in 0..n {
        w.extend((((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 650.0) as i16).to_le_bytes());
    }
    w
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (file, kind, times) = (&a[1], a[2].as_str(), a[3].parse::<u32>().unwrap());
    let flash = || Command::new("cmd").args(["/c", "exit"]).creation_flags(0x10).spawn().unwrap();
    for _ in 0..times {
        match kind {
            "console" => {
                let mut c = flash();
                log(file, kind, c.id());
                c.wait().unwrap();
                sleep(Duration::from_millis(200));
            }
            "orphan" => {
                Command::new(&a[0]).args([file, "orphan_child", "1"]).spawn().unwrap().wait().unwrap();
                sleep(Duration::from_millis(350));
            }
            "orphan_child" => log(file, "orphan", flash().id()),
            _ => {
                log(file, kind, std::process::id());
                let wav = tone(150);
                unsafe { PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_SYNC) }.ok().unwrap();
                sleep(Duration::from_millis(1250));
            }
        }
    }
}
