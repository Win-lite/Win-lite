use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources.rc");
    println!("cargo:rerun-if-changed=assets/rust-explorer.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let res_path = out_dir.join("resources.res");

    let status = Command::new("zig")
        .args(["rc", "/fo"])
        .arg(&res_path)
        .arg("resources.rc")
        .status()
        .expect("Failed to run `zig rc`");

    if !status.success() {
        panic!("`zig rc` failed with status {status}");
    }

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}
