use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/logo.png");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );

        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
        let res_path = out_dir.join("app.res");
        let status = Command::new("rc.exe")
            .args([
                "/nologo",
                "/fo",
                res_path.to_str().expect("invalid OUT_DIR"),
                "assets\\app.rc",
            ])
            .status()
            .expect("failed to invoke rc.exe from Windows SDK");
        assert!(status.success(), "rc.exe failed with status {status}");
        println!("cargo:rustc-link-arg={}", res_path.display());
    }
}
