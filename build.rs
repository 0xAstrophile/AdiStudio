//! Embeds the AdiStudio icon and VERSIONINFO (packaging/windows/app.rc).
//! Uses windres when available (produces a .res for MSVC/lld-link and a
//! COFF object for GNU), so cross-built executables are never blank-icon.

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/adistudio.ico");
    println!("cargo:rerun-if-changed=packaging/windows/app.rc");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let rc = manifest.join("packaging/windows/app.rc");
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let gnu = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let (format, file) = if gnu {
        ("coff", "adistudio-resources.o")
    } else {
        ("res", "adistudio.res")
    };
    let output = out_dir.join(file);
    let status = std::process::Command::new(&windres)
        .arg("--input-format=rc")
        .arg(format!("--output-format={format}"))
        .arg(&rc)
        .arg(&output)
        .current_dir(manifest.join("packaging/windows"))
        .status();
    match status {
        Ok(st) if st.success() && output.exists() => {
            println!("cargo:rustc-link-arg-bins={}", output.display());
        }
        _ => {
            // On a native Windows build without windres, fall back to rc.exe.
            let res = out_dir.join("adistudio.res");
            let ok = std::process::Command::new("rc.exe")
                .arg(format!("/fo{}", res.display()))
                .arg(&rc)
                .current_dir(manifest.join("packaging/windows"))
                .status()
                .map(|st| st.success())
                .unwrap_or(false);
            if ok && res.exists() {
                println!("cargo:rustc-link-arg-bins={}", res.display());
            } else {
                println!("cargo:warning=AdiStudio: no resource compiler found; icon/VERSIONINFO not embedded");
            }
        }
    }
}
