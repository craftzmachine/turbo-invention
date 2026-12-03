fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/pdf-compressor.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let (tool, output, args): (&str, std::path::PathBuf, Vec<String>) = if target_env == "msvc" {
        let output = out_dir.join("pdf-compressor-icon.res");
        (
            "rc.exe",
            output.clone(),
            vec![
                "/nologo".into(),
                format!("/fo{}", output.display()),
                "app.rc".into(),
            ],
        )
    } else {
        let output = out_dir.join("pdf-compressor-icon.o");
        (
            "windres.exe",
            output.clone(),
            vec![
                "app.rc".into(),
                "-O".into(),
                "coff".into(),
                "-o".into(),
                output.to_string_lossy().into_owned(),
            ],
        )
    };

    let result = std::process::Command::new(tool)
        .args(&args)
        .current_dir(manifest_dir.join("assets"))
        .output();

    match result {
        Ok(result) if result.status.success() => {
            println!("cargo:rustc-link-arg-bins={}", output.display());
        }
        Ok(result) => {
            println!(
                "cargo:warning={tool} could not embed the executable icon: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            );
            println!(
                "cargo:warning=The app window still uses assets/pdf-compressor.rgba as its icon."
            );
        }
        Err(_) => {
            println!(
                "cargo:warning={tool} was not found; the executable will not have a File Explorer icon."
            );
            println!(
                "cargo:warning=Install the Windows resource compiler from your GNU/MSVC toolchain to embed assets/pdf-compressor.ico."
            );
        }
    }
}
