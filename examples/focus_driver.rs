//! Produces real clicks and unprompted focus changes between its own two windows.
//! Usage: focus_driver <truth.tsv>

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const GIVE: u32 = WM_APP + 1; // hand the front to the window in wparam
const FLASH: u32 = WM_APP + 2; // open and close a console

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            GIVE => {
                let _ = SetForegroundWindow(HWND(w.0 as _));
            }
            FLASH => {
                let _ = Command::new("cmd").args(["/c", "exit"]).creation_flags(0x10).spawn(); // CREATE_NEW_CONSOLE
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

fn window(x: i32) {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("wwt_test"), ..Default::default() };
        RegisterClassW(&class);
        let h = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("wwt_test"),
            w!("whatwasthat test"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            x,
            200,
            300,
            160,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap();
        println!("{}", h.0 as usize);
        std::io::stdout().flush().unwrap();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

fn pause(ms: u64) {
    sleep(Duration::from_millis(ms));
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "window" {
        return window(a[2].parse().unwrap());
    }
    let mut out = std::fs::File::create(&a[1]).unwrap();
    let mut kids = Vec::new();
    let mut wins = Vec::new();
    for x in ["200", "560"] {
        let mut k = Command::new(&a[0]).args(["window", x]).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(k.stdout.take().unwrap()).read_line(&mut line).unwrap();
        wins.push((HWND(line.trim().parse::<usize>().unwrap() as _), k.id()));
        kids.push(k);
    }
    let mut log = |kind: &str, pid: u32| {
        let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
        writeln!(out, "{t}\t{kind}\t{pid}").unwrap();
    };
    pause(1200);
    unsafe {
        let mut home = POINT::default();
        let _ = GetCursorPos(&mut home);
        for i in 0..10 {
            let (h, pid) = wins[i % 2];
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).unwrap();
            let p = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 + 20 };
            let _ = SetCursorPos(p.x, p.y);
            if WindowFromPoint(p) != h {
                log("SKIPPED", pid); // never click on anyone else's window
                continue;
            }
            log("click", pid);
            let mouse = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
            SendInput(&[mouse(MOUSEEVENTF_LEFTDOWN)], size_of::<INPUT>() as i32);
            pause(if i < 5 { 5 } else { 80 }); // very short and normal clicks
            SendInput(&[mouse(MOUSEEVENTF_LEFTUP)], size_of::<INPUT>() as i32);
            pause(400);
        }
        let _ = SetCursorPos(home.x, home.y);
        pause(1000);
        for i in 0..10 {
            let (h, pid) = wins[i % 2];
            let (other, _) = wins[(i + 1) % 2];
            if GetForegroundWindow() != other {
                log("SKIPPED", pid);
            } else {
                log("steal", pid);
                let _ = PostMessageW(Some(other), GIVE, WPARAM(h.0 as usize), LPARAM(0));
            }
            pause(900);
        }
        for _ in 0..4 {
            let (h, pid) = wins[1];
            log(if GetForegroundWindow() == h { "flash" } else { "SKIPPED" }, pid);
            let _ = PostMessageW(Some(h), FLASH, WPARAM(0), LPARAM(0));
            pause(1100);
        }
        for (h, _) in &wins {
            let _ = PostMessageW(Some(*h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    for mut k in kids {
        let _ = k.wait();
    }
}
