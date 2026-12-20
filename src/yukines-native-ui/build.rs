use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    // Static SDL's Cocoa code uses @available for newer APIs. Rust's
    // -nodefaultlibs omits Clang's __isPlatformVersionAtLeast implementation.
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    let output = Command::new("xcrun")
        .args([
            "--sdk",
            "macosx",
            "clang",
            "--print-file-name=libclang_rt.osx.a",
        ])
        .output()
        .expect("locate the macOS Clang runtime with xcrun");
    let file = String::from_utf8(output.stdout).expect("Clang runtime path");
    let runtime = Path::new(file.trim());
    assert!(
        output.status.success() && runtime.is_file(),
        "Could not find libclang_rt.osx.a in the active macOS toolchain"
    );
    println!(
        "cargo:rustc-link-search=native={}",
        runtime.parent().unwrap().display()
    );
    println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
}
