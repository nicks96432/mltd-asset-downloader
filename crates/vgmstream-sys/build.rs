use std::env::var;
use std::path::{Path, PathBuf};

fn main() {
    let target_os = var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let vgmstream_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("vgmstream");

    let wasi_sysroot = (target_os == "wasi").then(wasi_sysroot);

    build(&vgmstream_path, &target_os, wasi_sysroot.as_deref());

    let mut bindings = bindgen::Builder::default()
        .header(vgmstream_path.join("src").join("libvgmstream.h").to_string_lossy())
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    if let Some(sysroot) = &wasi_sysroot {
        // wasm32 clang hides symbols by default, and bindgen skips hidden functions
        bindings = bindings
            .clang_arg(format!("--sysroot={}", sysroot.display()))
            .clang_arg("-fvisibility=default");
    }

    let out_path = PathBuf::from(var("OUT_DIR").unwrap());
    bindings
        .generate()
        .expect("Unable to generate bindings")
        .write_to_file(out_path.join("bindings.rs"))
        .expect("cannot write bindings");
}

const fn bool_to_str(enabled: bool) -> &'static str {
    if enabled { "ON" } else { "OFF" }
}

fn build(vgmstream_path: &Path, target_os: &str, wasi_sysroot: Option<&Path>) {
    let crt_static = var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default().contains("crt-static");

    let mut config = cmake::Config::new(vgmstream_path);

    config
        .no_build_target(true)
        .define("BUILD_AUDACIOUS", bool_to_str(false))
        .define("BUILD_CLI", bool_to_str(false))
        .define("BUILD_FB2K", bool_to_str(false))
        .define("BUILD_STATIC", bool_to_str(cfg!(feature = "static")))
        .define("BUILD_V123", bool_to_str(false))
        .define("BUILD_WINAMP", bool_to_str(false))
        .define("BUILD_XMPLAY", bool_to_str(false))
        .define("USE_ATRAC9", bool_to_str(cfg!(feature = "atrac9")))
        .define("USE_CELT", bool_to_str(cfg!(feature = "celt")))
        .define("USE_FFMPEG", bool_to_str(cfg!(feature = "ffmpeg")))
        .define("USE_G719", bool_to_str(cfg!(feature = "g719")))
        .define("USE_G7221", bool_to_str(cfg!(feature = "g7221")))
        .define("USE_MPEG", bool_to_str(cfg!(feature = "mpeg")))
        .define("USE_SPEEX", bool_to_str(cfg!(feature = "speex")))
        .define("USE_VORBIS", bool_to_str(cfg!(feature = "vorbis")))
        .define(
            "CMAKE_MSVC_RUNTIME_LIBRARY",
            format!("MultiThreaded{}", if crt_static { "" } else { "DLL" }),
        );

    if var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        config.cflag("/MP");
    }

    if target_os == "windows" {
        // vgmstream opens non-ASCII paths with the wide-character API only if both are defined
        config.cflag("-DVGM_STDIO_UNICODE").cflag("-DWIN32");
    }

    if let Some(sysroot) = wasi_sysroot {
        let toolchain = Path::new(env!("CARGO_MANIFEST_DIR")).join("wasi.cmake");
        println!("cargo:rerun-if-changed={}", toolchain.display());

        // Visual Studio generator cannot target WASI
        println!("cargo:rerun-if-env-changed=CMAKE_GENERATOR");
        if cfg!(windows) && var("CMAKE_GENERATOR").is_err() {
            config.generator("Ninja");
        }

        config
            .define("CMAKE_TOOLCHAIN_FILE", toolchain)
            .define("WASI_SYSROOT", sysroot)
            .define("WASI_TARGET", var("TARGET").unwrap());
    }

    let dst = config.build();

    let mut search_path = dst.join("build").join("src");
    // only Visual Studio generator puts the outputs in a directory per configuration
    if target_os == "windows" && search_path.join(config.get_profile()).is_dir() {
        search_path = search_path.join(config.get_profile());
    }
    println!("cargo:rustc-link-search=native={}", search_path.display());

    let lib_name = if target_os == "windows" { "libvgmstream" } else { "vgmstream" };
    println!("cargo:rustc-link-lib={}", lib_name);
}

fn wasi_sysroot() -> PathBuf {
    println!("cargo:rerun-if-env-changed=WASI_SYSROOT");
    println!("cargo:rerun-if-env-changed=WASI_SDK_PATH");

    if let Ok(sysroot) = var("WASI_SYSROOT") {
        return PathBuf::from(sysroot);
    }
    if let Ok(sdk) = var("WASI_SDK_PATH") {
        return Path::new(&sdk).join("share").join("wasi-sysroot");
    }
    panic!("set WASI_SYSROOT (or WASI_SDK_PATH) to build vgmstream for WASI");
}
