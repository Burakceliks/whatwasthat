//! Puts the icon, manifest and version into the program, using the resource compiler of the Windows SDK.
use std::path::PathBuf;
use std::{env, fs, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let assets = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    // Short names next to the script: the resource compiler dislikes long paths.
    for f in ["icon.ico", "app.manifest"] {
        fs::copy(assets.join(f), out.join(f)).unwrap();
    }
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let n = v.replace('.', ",") + ",0";
    let rc = format!(
        r#"1 ICON "icon.ico"
1 24 "app.manifest"
1 VERSIONINFO FILEVERSION {n} PRODUCTVERSION {n}
{{ BLOCK "StringFileInfo" {{ BLOCK "040904b0" {{
  VALUE "FileDescription", "whatwasthat"
  VALUE "ProductName", "whatwasthat"
  VALUE "FileVersion", "{v}"
  VALUE "ProductVersion", "{v}"
  VALUE "OriginalFilename", "whatwasthat.exe"
  VALUE "LegalCopyright", "MIT License"
}} }} BLOCK "VarFileInfo" {{ VALUE "Translation", 0x409, 1200 }} }}
"#
    );
    fs::write(out.join("app.rc"), rc).unwrap();
    let kits = PathBuf::from(env::var("ProgramFiles(x86)").unwrap()).join(r"Windows Kits\10\bin");
    let mut found: Vec<PathBuf> = fs::read_dir(&kits)
        .expect("Windows SDK not found")
        .flatten()
        .map(|d| d.path().join(r"x64\rc.exe"))
        .filter(|p| p.exists())
        .collect();
    found.sort();
    let rc = found.last().expect("rc.exe not found in the Windows SDK");
    let done = Command::new(rc).current_dir(&out).args(["/nologo", "/fo", "app.res", "app.rc"]).status().unwrap();
    assert!(done.success(), "rc.exe failed");
    println!("cargo:rustc-link-arg-bins={}", out.join("app.res").display());
}
