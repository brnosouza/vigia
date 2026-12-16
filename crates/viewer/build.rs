fn main() {
    // Fedora runtime packages omit the unversioned linker names used by GPUI.
    #[cfg(target_os = "linux")]
    if std::env::var("HOST") == std::env::var("TARGET") {
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        for (name, abi) in [("xcb", 1), ("xkbcommon", 0), ("xkbcommon-x11", 0)] {
            let lib = format!("lib{name}.so");
            let runtime = std::path::PathBuf::from(format!("/usr/lib64/{lib}.{abi}"));
            if runtime.exists() && !out.join(&lib).exists() {
                std::os::unix::fs::symlink(runtime, out.join(lib)).unwrap();
            }
        }
        println!("cargo:rustc-link-search=native={}", out.display());
    }
}
