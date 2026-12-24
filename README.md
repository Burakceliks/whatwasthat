# whatwasthat

**A black window flashes. A sound plays. Something jumps in front of what you were typing. What was that?**

Press `Ctrl+Alt+W` and see which program did it.

<img src="assets/screenshot.png" width="440" alt="A list of the last 60 seconds: Contoso Updater flashed a black window, Fabrikam Music made a sound, the scheduled task Nightly Cleanup flashed a black window four times, Northwind Chat jumped to the front">

[**Download for Windows 10 and 11**](../../releases/latest): one file, under 1 MB, nothing to install.

## What it catches

| | |
|---|---|
| **Black windows** that open and close before you can read them | Names the program *behind* `cmd.exe` or PowerShell, even if it has already ended |
| **Scheduled tasks** | Names the task, instead of the useless `svchost.exe` |
| **Sounds** out of nowhere | Names the program, on any speaker or headset |
| **Windows that jump to the front** | Only if you did not click, press Enter or switch yourself |

If it is not sure, it says *Not found*. It never guesses.

## Private by design

- It never records keys, window titles or audio. To tell your own window switches apart, it only checks *when* a mouse button, Enter, Alt or the Windows key was last pressed.
- Events stay in memory for 60 seconds and are then gone. Nothing is written to disk.
- It never connects to the internet, and it does not need administrator rights.

## Light

Idle on a 4-core PC: about 0.03 % CPU and 3 MB of private memory. Measured on Windows 10; the numbers on your PC will differ.

## Use

1. Run `whatwasthat.exe`. A violet **?** appears in the tray. Windows may hide it behind the **^** arrow.
2. When something odd happens, press `Ctrl+Alt+W` or click the icon.
3. **Copy** gives you text for a forum post, without folder names. **Open file location** shows you the program.

Right-click the icon to change the shortcut, start with Windows, or quit. In the list, `↑` `↓` choose, `Enter` opens the location, `Ctrl+C` copies and `Esc` closes.

Want to see it first? Run `whatwasthat.exe --demo` for made-up sample data.

### "Windows protected your PC"

The program is not signed, because certificates cost money every year. You can compare the file with the SHA-256 on the release page, or build it yourself.

## Known limits

- It only sees what happens while it is running.
- On Windows 11, consoles can open inside Windows Terminal. There is support for that, but it has not been tested on a real Windows 11 PC yet. [Reports are welcome.](../../issues)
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
