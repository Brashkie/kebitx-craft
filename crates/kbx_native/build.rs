//! Builds Kebitx's Zig, C and assembly parts with the Zig toolchain (which
//! ships a C compiler and an assembler) and its Fortran with gfortran, into
//! static libraries for rustc. Uses only `std`: no `cc` crate, no build
//! dependencies.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Sources; those of the `_TWICE` lists twice, for CPUs with and without AVX2.
const C: [&str; 5] = ["post", "geom", "vivid", "fall", "confine"];
const C_TWICE: [&str; 1] = ["bits"];
const ZIG_TWICE: [&str; 1] = ["noise"];
const FORTRAN: [&str; 1] = ["vlight"];
const FORTRAN_TWICE: [&str; 1] = ["flood"];
const ASM: [&str; 6] = ["crc32", "scale", "walk", "lightvol", "pack", "lod"];

fn run(cmd: &mut Command, missing: &str) {
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("cannot run {:?} ({e}).\n{missing}", cmd.get_program()));
    assert!(status.success(), "command failed: {cmd:?}");
}

fn zig(cmd: &mut Command) {
    run(
        cmd,
        "Kebitx builds its Zig, C and ASM parts with the Zig toolchain:\ninstall Zig 0.14 (https://ziglang.org/download/) and put it on PATH.",
    );
}

/// gfortran 9 or later: `KBX_GFORTRAN`, the one on PATH, or where MSYS2 and
/// others put it.
fn gfortran() -> Command {
    println!("cargo:rerun-if-env-changed=KBX_GFORTRAN");
    let version = |p: &str| -> Option<u32> {
        let o = Command::new(p).arg("-dumpversion").output().ok()?;
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .split('.')
            .next()?
            .parse()
            .ok()
    };
    let usual = [
        "gfortran",
        "C:/msys64/ucrt64/bin/gfortran.exe",
        "C:/msys64/mingw64/bin/gfortran.exe",
        "C:/mingw64/bin/gfortran.exe",
    ];
    let found = || {
        usual
            .into_iter()
            .find(|p| version(p) >= Some(9))
            .unwrap_or("gfortran")
            .to_string()
    };
    let path = env::var("KBX_GFORTRAN").unwrap_or_else(|_| found());
    let mut c = Command::new(&path);
    // Its own programs look for their libraries next to it.
    if let Some(dir) = Path::new(&path)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        let before = env::var_os("PATH").unwrap_or_default();
        let all = std::iter::once(dir.to_path_buf()).chain(env::split_paths(&before));
        c.env("PATH", env::join_paths(all).unwrap());
    }
    c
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
    let linux = zig_target.contains("linux");
    // Same CPU baseline as the Rust code: `target-cpu=native` if rustc uses it.
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    // (zig cc spells the portable levels `-mcpu=...`, not `-march=x86-64`.
    // Without "slow_unaligned_mem_32" the AVX2 parts do not read in halves,
    // for the sake of CPUs that have no AVX2: up to 25 % faster.)
    let (zig_cpu, cc_arch) = if flags.contains("target-cpu=native") {
        // (The compiler likes AVX2 gathers; with the fixes for "Downfall" they
        // are several times slower than plain loads.)
        ("native-fast_gather", "-mcpu=native-fast_gather")
    } else if flags.contains("target-cpu=x86-64-v2") {
        (
            "x86_64_v2-slow_unaligned_mem_32",
            "-mcpu=x86_64_v2-slow_unaligned_mem_32",
        )
    } else {
        ("baseline", "-mcpu=baseline")
    };
    // Linux executables are position-independent; Windows needs no flag.
    let pic: &[&str] = if linux { &["-fPIC"] } else { &[] };

    for dir in ["zig", "c", "asm", "fortran"] {
        println!("cargo:rerun-if-changed={}", manifest.join(dir).display());
    }
    let src = |dir: &str, name: &str, ext: &str| manifest.join(dir).join(format!("{name}.{ext}"));
    let path = |p: &Path| p.to_str().unwrap().to_owned();
    let zig_command = || {
        let mut c = Command::new("zig");
        c.current_dir(&out)
            .env("ZIG_LOCAL_CACHE_DIR", out.join("zig-cache"));
        c
    };
    let mut objects: Vec<PathBuf> = Vec::new();
    let mut object = |name: String| {
        objects.push(out.join(name + ".o"));
        objects.last().unwrap().clone()
    };

    // Zig -> static library.
    zig(zig_command()
        .args([
            "build-lib",
            "-target",
            zig_target,
            "-O",
            "ReleaseFast",
            "-mcpu",
            zig_cpu,
            "-fstrip",
        ])
        .args(pic)
        .args(["--name", "kbx_zig"])
        .arg(format!(
            "-femit-bin={}",
            path(&out.join(lib_name("kbx_zig", zig_target)))
        ))
        .arg(src("zig", "kbx", "zig")));

    for n in ZIG_TWICE {
        for (suffix, cpu) in [
            ("_avx2", format!("{zig_cpu}+avx2")),
            ("_sse41", "x86_64_v2".to_string()),
        ] {
            zig(zig_command()
                .args([
                    "build-obj",
                    "-target",
                    zig_target,
                    "-O",
                    "ReleaseFast",
                    "-mcpu",
                    &cpu,
                    "-fstrip",
                ])
                .args(pic)
                .arg(format!(
                    "-femit-bin={}",
                    path(&object(format!("{n}{suffix}_z")))
                ))
                .arg(src("zig", n, "zig")));
        }
    }

    // C. `-ffp-contract=off`: clang would otherwise fuse a*b+c into FMA and
    // round differently from the reference.
    let mut c = |name: &str, suffix: &str, more: &[&str]| {
        zig(zig_command()
            .args([
                "cc",
                "-target",
                zig_target,
                "-O3",
                cc_arch,
                "-ffp-contract=off",
                "-fno-stack-protector",
                "-c",
            ])
            .args(pic)
            .args(more)
            .arg(src("c", name, "c"))
            .arg("-o")
            .arg(object(format!("{name}{suffix}_c"))));
    };
    C.iter()
        .filter(|&&n| linux || n != "confine")
        .for_each(|n| c(n, "", &[]));
    for n in C_TWICE {
        c(n, "_avx2", &["-DWIDE", "-mavx2"]);
        c(n, "_sse41", &["-msse4.1"]);
    }

    // Fortran, only arithmetic on arrays: nothing of its run-time library.
    let once = FORTRAN.map(|n| (n, vec![("", &["-msse4.1"][..])]));
    let twice = FORTRAN_TWICE.map(|n| {
        (
            n,
            vec![
                ("_avx2", &["-DWIDE", "-mavx2", "-mtune=haswell"][..]),
                ("_sse41", &["-msse4.1"]),
            ],
        )
    });
    for (n, builds) in once.into_iter().chain(twice) {
        for (suffix, more) in builds {
            let mut f = gfortran();
            f.current_dir(&out)
                .args([
                    "-O3",
                    "-fwrapv",
                    "-fno-trapping-math",
                    "-ffp-contract=off",
                    "-fno-stack-protector",
                    "-cpp",
                    "-c",
                ])
                .args(more)
                .args(pic)
                // Objects for the linker of Microsoft: without calls to mingw's library.
                .args(if cfg!(windows) {
                    &["-mno-stack-arg-probe"][..]
                } else {
                    &[]
                })
                .arg(src("fortran", n, "F90"))
                .arg("-o")
                .arg(object(format!("{n}{suffix}_f")));
            run(
                &mut f,
                "Kebitx builds its Fortran parts with gfortran 9 or later: on Linux it is a package (gfortran),\non Windows it comes with MSYS2 (pacman -S mingw-w64-ucrt-x86_64-gcc-fortran).\nPut it on PATH, or its whole path in KBX_GFORTRAN.",
            );
        }
    }

    // Assembly (.S, preprocessed for the Win64 / System V prologues).
    for name in ASM {
        zig(zig_command()
            .args(["cc", "-target", zig_target, "-c", "-I"])
            .arg(manifest.join("asm"))
            .arg(src("asm", name, "S"))
            .arg("-o")
            .arg(object(format!("{name}_asm"))));
    }

    let archive = out.join(lib_name("kbx_parts", zig_target));
    let _ = std::fs::remove_file(&archive);
    zig(zig_command()
        .args(["ar", "rcs"])
        .arg(&archive)
        .args(&objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=kbx_parts");
    println!("cargo:rustc-link-lib=static=kbx_zig");
}

fn lib_name(name: &str, zig_target: &str) -> String {
    if zig_target.ends_with("msvc") {
        format!("{name}.lib")
    } else {
        format!("lib{name}.a")
    }
}
