use std::{env, path::PathBuf, process::Command};

fn run(command: &mut Command) {
    let status = command
        .status()
        .unwrap_or_else(|err| panic!("could not run {command:?}: {err}"));
    assert!(status.success(), "{command:?} failed with {status}");
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        arch => panic!("unsupported macOS architecture: {arch:?}"),
    };
    let floor = env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "15.0".into());
    let target = format!("{arch}-apple-macos{floor}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    println!("cargo:rerun-if-changed=native/apple_media.h");

    let mut objects = Vec::new();
    for name in ["camera", "screen", "h264"] {
        let source = format!("native/{name}.m");
        let object = out.join(format!("{name}.o"));
        println!("cargo:rerun-if-changed={source}");
        run(Command::new("xcrun")
            .args(["--sdk", "macosx", "clang", "-target", &target])
            .args([
                "-fobjc-arc",
                "-O2",
                "-Wall",
                "-Wextra",
                "-Werror=unguarded-availability-new",
            ])
            .args(["-c", &source, "-o"])
            .arg(&object));
        objects.push(object);
    }
    run(Command::new("xcrun")
        .args(["--sdk", "macosx", "libtool", "-static", "-o"])
        .arg(out.join("libgravecord_apple_media.a"))
        .args(objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=gravecord_apple_media");
    println!("cargo:rustc-link-lib=objc");
    for framework in [
        "AppKit",
        "AVFoundation",
        "CoreGraphics",
        "CoreMedia",
        "CoreVideo",
        "Foundation",
        "ScreenCaptureKit",
        "VideoToolbox",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
