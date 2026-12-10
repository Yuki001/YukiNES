use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = manifest_dir.join("app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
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
