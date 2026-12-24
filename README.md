# whatwasthat

**A black window flashes. A sound plays. Your microphone turns on. What was that? And should I worry?**

Press `Ctrl+Alt+W` and see which program did it, who signed it and where it runs from.

<img src="assets/screenshot.png" width="440" alt="A list of events: updater.exe flashed a black window and is marked as not signed and running from a temporary folder, Northwind Chat turned on the microphone, the scheduled task Nightly Cleanup flashed a black window four times, Fabrikam Music made a sound, Contoso Sync was added to Windows startup">

[**Download for Windows 10 and 11**](../../releases/latest): one file, under 1 MB, nothing to install.

## What it catches

| | |
|---|---|
| **Black windows** that open and close before you can read them | Names the program *behind* `cmd.exe` or PowerShell, even if it has already ended |
| **Scheduled tasks** | Names the task, instead of the useless `svchost.exe` |
| **Sounds** out of nowhere | Names the program, on any speaker or headset |
| **Windows that jump to the front** | Only if you did not click, press Enter or switch yourself |
| **Microphone and camera** | Names the program that turned them on |
| **New startup programs** | Tells you when something was added to Windows startup, the Startup folder or the scheduled tasks |
| **First time on the internet** | Names programs that have never been online before, and what started them. On the first day it learns, and shows only odd ones |

The first four stay in the list for a minute, the others for a day. If it is not sure who did something, it says *Not found*. It never guesses.

## Should I worry?

Each program comes with two facts: **who signed it**, and whether it runs from a **temporary or download folder**. Odd ones are marked with ⚠. Choose a row and a sentence below the list explains what it means, and what well-known programs such as `curl.exe` are for.

**This is not an antivirus and it does not judge.** Many good programs are not signed, and some bad ones are. If something looks strange, press **Search VirusTotal**: your browser opens the page about this exact file, with the opinion of dozens of antivirus programs.

## Private by design

- **It never records** keys, window titles, audio, video or internet addresses. To tell your own window switches apart, it only checks *when* a mouse button, Enter, Alt or the Windows key was last pressed.
- **It never connects to the internet.** The only exception is your own click on *Search VirusTotal*, which opens your browser with the file's SHA-256 fingerprint. The file itself stays on your PC.
- **History is off** until you turn it on. It then keeps times and program names on this PC for 30 days. You can delete it from the menu.
- To know what "new" means, it keeps a small list of programs it has seen in `%LOCALAPPDATA%\whatwasthat\known.txt`.
- It does not need administrator rights.

## Light

Idle on a 4-core PC: 0.1 to 0.2 % CPU and 4 to 6 MB of private memory. The very first start takes a few seconds of extra work. Measured on Windows 10; the numbers on your PC will differ.

## Use

1. Run `whatwasthat.exe`. A violet **?** appears in the tray. Windows may hide it behind the **^** arrow.
2. When something odd happens, press `Ctrl+Alt+W` or click the icon.
3. **Copy** gives you text for a forum post, without folder names. **Open file location** shows you the program.
4. **History** shows older events, if you turned it on.

Right-click the icon to change the shortcut, start with Windows, keep or delete the history, or quit. In the list, `↑` `↓` choose, `Enter` opens the location, `Ctrl+C` copies, `Tab` switches to the history and `Esc` closes.

Want to see it first? Run `whatwasthat.exe --demo` for made-up sample data.

### "Windows protected your PC"

The program is not signed, because certificates cost money every year. You can compare the file with the SHA-256 on the release page, or build it yourself.

## Known limits

- It only sees what happens while it is running.
- On Windows 11, consoles can open inside Windows Terminal. There is support for that, but it has not been tested on a real Windows 11 PC yet. [Reports are welcome.](../../issues)
- A malicious program with administrator rights can hide from it. It helps you notice things. It does not protect you.
- It sees which program goes online, not where to. It can miss connections shorter than two seconds and programs that only use UDP.
- New scheduled tasks are noticed within ten minutes. Those under `\Microsoft\Windows` are skipped, because Windows changes them all the time.
- If two scheduled tasks start the same program within three seconds, it says *Not found*.
- A program you start yourself may count as "jumped to the front" if it needs longer than 30 seconds to appear.

## Build

You need [Rust](https://rustup.rs) and the Windows SDK, which comes with the Visual Studio C++ build tools.

```
cargo build --release
cargo test
```

The only dependency is Microsoft's [`windows`](https://crates.io/crates/windows) crate. The programs in `examples` create real flashes, sounds and focus changes to test against.

If linking fails with `LNK1104`, the folder path is too long. Move the project somewhere shorter.

## License

[MIT](LICENSE)
