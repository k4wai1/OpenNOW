fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_SYSROOT_DIR");
    println!("cargo:rustc-check-cfg=cfg(ffmpeg6)");
    if let Ok(output) = std::process::Command::new("pkg-config")
        .args(["--modversion", "libavcodec"])
        .output()
    {
        if output.status.success() {
            let version = String::from_utf8_lossy(&output.stdout);
            if version.trim_start().starts_with("60.") {
                println!("cargo:rustc-cfg=ffmpeg6");
            }
        }
    }
}
