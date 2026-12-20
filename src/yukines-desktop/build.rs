use std::fs;
use std::path::{Path, PathBuf};

// A probe can be run from a copied standalone build, away from the checkout.
// Record the build's own revision. Source archives still build without Git.
fn source_revision() {
    fn git(args: &[&str]) -> Option<String> {
        let output = std::process::Command::new("git")
            .arg("--no-optional-locks")
            .args(args)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
    }
    let Some(head) = git(&["rev-parse", "--verify", "HEAD"]) else {
        return;
    };
    if !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    let reference = git(&["symbolic-ref", "-q", "HEAD"]);
    for name in ["HEAD", "packed-refs"]
        .into_iter()
        .chain(reference.as_deref())
    {
        if let Some(path) = git(&["rev-parse", "--git-path", name]) {
            if Path::new(&path).is_file() {
                println!("cargo:rerun-if-changed={path}");
            }
        }
    }
    let sources = [
        "src",
        "Cargo.toml",
        "build.rs",
        "../Cargo.toml",
        "../Cargo.lock",
        "../.cargo",
        "app.manifest",
        "app.ico",
        "app.rc",
        "../yukines-native-ui",
        "../yukines-core",
        "../yukines-bridge",
    ];
    for path in sources {
        println!("cargo:rerun-if-changed={path}");
    }
    let mut status = vec!["status", "--porcelain", "--untracked-files=all", "--"];
    status.extend(sources);
    status.extend([
        "Locales",
        "Shaders",
        "Skins",
        ":(top,exclude,glob)**/.DS_Store",
    ]);
    if let Some(changes) = git(&status) {
        println!("cargo:rustc-env=YUKINES_DIRTY={}", !changes.is_empty());
    }
    println!("cargo:rustc-env=YUKINES_REVISION={head}");
}

fn main() {
    source_revision();
    println!("cargo:rerun-if-changed=app.manifest");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = manifest_dir.join("app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
        embed_app_icon(&manifest_dir);
    }

    // Copy external WGSL shaders and locale packs beside target binary (`target/{debug,release}/{Shaders,Locales}/`).
    let src_shaders = manifest_dir.join("Shaders");
    println!("cargo:rerun-if-changed={}", src_shaders.display());
    let src_locales = manifest_dir.join("Locales");
    println!("cargo:rerun-if-changed={}", src_locales.display());
    let src_skins = manifest_dir.join("Skins");
    println!("cargo:rerun-if-changed={}", src_skins.display());
    if let Ok(out_dir) = std::env::var("OUT_DIR") {
        // OUT_DIR = <target>/<profile>/build/<pkg-hash>/out
        let out_path = PathBuf::from(out_dir);
        if let Some(profile_dir) = out_path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
        {
            let dst_shaders = profile_dir.join("Shaders");
            sync_dir_all(&src_shaders, &dst_shaders).expect("sync external shaders");
            let dst_locales = profile_dir.join("Locales");
            sync_dir_all(&src_locales, &dst_locales).expect("sync external locales");
            for skin in ["famicom-girl", "snow-girl", "contra-girl"] {
                copy_dir_all(&src_skins.join(skin), &profile_dir.join("Skins").join(skin))
                    .expect("copy external skin assets");
            }
        }
    }
}

fn embed_app_icon(manifest_dir: &Path) {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    let target = std::env::var("TARGET").expect("Cargo target");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    let resource = out_dir.join("app.res");
    let status = find_msvc_tools::find(&target, "rc.exe")
        .expect("Windows SDK resource compiler (rc.exe)")
        .current_dir(manifest_dir)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("app.rc")
        .status()
        .expect("run Windows SDK resource compiler");
    assert!(status.success(), "compile Windows icon resource: {status}");
    println!("cargo:rustc-link-arg-bins={}", resource.display());
}

fn sync_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(dst)? {
        let entry = entry?;
        let name = entry.file_name();
        let src_path = src.join(&name);
        let dst_path = entry.path();
        if !src_path.exists() {
            if dst_path.is_dir() {
                fs::remove_dir_all(&dst_path)?;
            } else {
                fs::remove_file(&dst_path)?;
            }
        }
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            sync_dir_all(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_all(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}
