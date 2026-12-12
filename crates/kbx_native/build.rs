//! Builds Kebitx's Zig, C and assembly parts with the Zig toolchain (which
//! ships a C compiler and an assembler), into static libraries for rustc.
//! Uses only `std`: no `cc` crate, no build dependencies.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(cmd: &mut Command) {
    let status = cmd.status().unwrap_or_else(|e| {
        panic!(
            "cannot run `zig` ({e}).\n\
             Kebitx builds its Zig, C and ASM parts with the Zig toolchain:\n\
             install Zig 0.14 (https://ziglang.org/download/) and put it on PATH."
        )
    });
    assert!(status.success(), "command failed: {cmd:?}");
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let zig_target = match target.as_str() {
        "x86_64-pc-windows-msvc" => "x86_64-windows-msvc",
        "x86_64-pc-windows-gnu" => "x86_64-windows-gnu",
        "x86_64-unknown-linux-gnu" => "x86_64-linux-gnu",
        t => panic!("kbx_native: unsupported target {t}"),
    };
    // Same CPU baseline as the Rust code: `target-cpu=native` if rustc uses it.
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    // (zig cc spells the portable levels `-mcpu=...`, not `-march=x86-64`.)
    let (zig_cpu, cc_arch) = if flags.contains("target-cpu=native") {
        ("native", "-march=native")
    } else if flags.contains("target-cpu=x86-64-v2") {
        ("x86_64_v2", "-mcpu=x86_64_v2")
    } else {
        ("baseline", "-mcpu=baseline")
    };

    // Linux executables are position-independent; Windows needs no flag.
    let pic: &[&str] = if zig_target.contains("linux") { &["-fPIC"] } else { &[] };

    let src = |p: &str| manifest.join(p);
    for p in [
        "zig/kbx.zig",
        "zig/noise.zig",
        "zig/lod.zig",
        "zig/vlight.zig",
        "c/light.c",
        "c/post.c",
        "c/geom.c",
        "c/vivid.c",
        "c/fall.c",
        "c/confine.c",
        "asm/abi.h",
        "asm/crc32.S",
        "asm/scale.S",
        "asm/walk.S",
        "asm/lightvol.S",
        "asm/pack.S",
    ] {
        println!("cargo:rerun-if-changed={}", src(p).display());
    }
    let zig = || {
        let mut c = Command::new("zig");
        c.current_dir(&out).env("ZIG_LOCAL_CACHE_DIR", out.join("zig-cache"));
        c
    };
    let obj = |name: &str| out.join(name);
    let path = |p: &Path| p.to_str().unwrap().to_owned();

    // Zig -> static library.
    run(zig()
        .args(["build-lib", "-target", zig_target, "-O", "ReleaseFast", "-mcpu", zig_cpu, "-fstrip"])
        .args(pic)
        .args(["--name", "kbx_zig"])
        .arg(format!("-femit-bin={}", path(&out.join(lib_name("kbx_zig", zig_target)))))
        .arg(src("zig/kbx.zig")));

    // C -> objects -> one archive. `-ffp-contract=off`: clang would otherwise
    // fuse a*b+c into FMA and round differently from the Rust reference.
    let mut c_sources = vec!["light", "post", "geom", "vivid", "fall"];
    if zig_target.contains("linux") {
        c_sources.push("confine");
    }
    for name in &c_sources {
        run(zig()
            .args(["cc", "-target", zig_target, "-O3", cc_arch, "-ffp-contract=off", "-fno-stack-protector", "-c"])
            .args(pic)
            .arg(src(&format!("c/{name}.c")))
            .arg("-o")
            .arg(obj(&format!("{name}.o"))));
    }
    let archive = out.join(lib_name("kbx_c", zig_target));
    let _ = std::fs::remove_file(&archive);
    run(zig().args(["ar", "rcs"]).arg(&archive).args(c_sources.iter().map(|n| obj(&format!("{n}.o")))));

    // Assembly (.S, preprocessed for the Win64 / System V prologues) -> archive.
    let asm_sources = ["crc32", "scale", "walk", "lightvol", "pack"];
    for name in asm_sources {
        run(zig()
            .args(["cc", "-target", zig_target, "-c", "-I"])
            .arg(src("asm"))
            .arg(src(&format!("asm/{name}.S")))
            .arg("-o")
            .arg(obj(&format!("{name}_asm.o"))));
    }
    let archive = out.join(lib_name("kbx_asm", zig_target));
    let _ = std::fs::remove_file(&archive);
    run(zig().args(["ar", "rcs"]).arg(&archive).args(asm_sources.map(|n| obj(&format!("{n}_asm.o")))));

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=kbx_asm");
    println!("cargo:rustc-link-lib=static=kbx_zig");
    println!("cargo:rustc-link-lib=static=kbx_c");
}

fn lib_name(name: &str, zig_target: &str) -> String {
    if zig_target.ends_with("msvc") { format!("{name}.lib") } else { format!("lib{name}.a") }
}
