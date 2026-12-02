use std::{env, path::PathBuf, process::Command};

fn main() {
    for file in ["resources/quietdesk.rc", "resources/quietdesk.ico", "resources/quietdesk.manifest"] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = out.join(if msvc { "quietdesk.res" } else { "quietdesk-resource.o" });
    let mut compiler = if msvc {
        let mut c = Command::new(env::var_os("RC").unwrap_or_else(|| "rc.exe".into()));
        c.args(["/nologo", "/fo"]).arg(&resource).arg("quietdesk.rc");
        c
    } else {
        let default = if cfg!(windows) { "windres" } else { "x86_64-w64-mingw32-windres" };
        let mut c = Command::new(env::var_os("WINDRES").unwrap_or_else(|| default.into()));
        c.args(["--input-format=rc", "--output-format=coff", "--input", "quietdesk.rc", "--output"]).arg(&resource);
        c
    };
    let status = compiler.current_dir("resources").status().expect("Windows SDK rc.exe or MinGW windres is required");
    assert!(status.success(), "Compiling QuietDesk Windows resources failed");
    println!("cargo:rustc-link-arg-bin=quietdesk={}", resource.display());
    if msvc {
        // The resource already contains our sole asInvoker/PerMonitorV2 application manifest.
        println!("cargo:rustc-link-arg-bin=quietdesk=/MANIFEST:NO");
    }
}
