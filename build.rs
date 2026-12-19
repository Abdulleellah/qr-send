// Embeds the icon, version info and manifest (assets/app.rc) into the exe with windres.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app_res.o");
    let status = Command::new("windres")
        .current_dir("assets")
        .args(["app.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status()
        .expect("windres not found (it ships with the MinGW toolchain)");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
