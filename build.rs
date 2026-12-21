use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.ico");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "gnu" {
        // Compile app.rc in a temp directory without spaces (MinGW windres splits spaces in -I/-o)
        let tmp = env::temp_dir().join("pwnnits_rc");
        let _ = fs::create_dir_all(&tmp);
        fs::copy("app.rc", tmp.join("app.rc")).expect("copy app.rc");
        fs::copy("app.manifest", tmp.join("app.manifest")).expect("copy app.manifest");
        fs::copy("app.ico", tmp.join("app.ico")).expect("copy app.ico");

        let obj_tmp = tmp.join("app_res.o");
        let status = Command::new("windres")
            .current_dir(&tmp)
            .args(["-O", "coff", "-i", "app.rc", "-o", "app_res.o"])
            .status()
            .expect("failed to run windres");
        assert!(status.success(), "windres failed");

        let obj_out = out_dir.join("app_res.o");
        fs::copy(&obj_tmp, &obj_out).expect("copy app_res.o");
        println!("cargo:rustc-link-arg={}", obj_out.display());
    }
}
