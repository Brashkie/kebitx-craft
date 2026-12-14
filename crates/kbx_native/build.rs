//! Builds Kebitx's Zig, C and assembly parts with the Zig toolchain (which
//! ships a C compiler and an assembler) and its Fortran with gfortran, into
//! static libraries for rustc. Uses only `std`: no `cc` crate, no build
//! dependencies.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Sources. On x86-64 those of the `_TWICE` lists are built twice, for CPUs
/// with and without AVX2, and once more as on any other CPU (`_port`, for
/// the tests that check it gives the same); elsewhere only that one.
const C: [&str; 4] = ["post", "geom", "fall", "confine"];
const C_TWICE: [&str; 1] = ["bits"];
/// x86-64 only (with AVX2): Vivid, and the light of lamps that move.
const C_X86: [&str; 1] = ["vivid"];
const ZIG_TWICE: [&str; 1] = ["noise"];
/// On every CPU (the LOD of the CPUs that are not x86-64).
const ZIG_PORT: [&str; 1] = ["lod"];
const FORTRAN: [&str; 1] = ["vlight"];
const FORTRAN_TWICE: [&str; 1] = ["flood"];
/// x86-64 only; the Rust side does without them elsewhere.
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
        "aarch64-unknown-linux-gnu" => "aarch64-linux-gnu",
        t => panic!("kbx_native: unsupported target {t}"),
    };
    let linux = zig_target.contains("linux");
    let x86 = zig_target.starts_with("x86_64");
    // Same CPU baseline as the Rust code: `target-cpu=native` if rustc uses it.
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    // "native" is the CPU of this machine: only when building for it.
    let flags = if env::var("HOST").ok().as_deref() == Some(&target) {
        flags
    } else {
        flags.replace("target-cpu=native", "")
    };
    // (zig cc spells the portable levels `-mcpu=...`, not `-march=x86-64`.
    // Without "slow_unaligned_mem_32" the AVX2 parts do not read in halves,
    // for the sake of CPUs that have no AVX2: up to 25 % faster.)
    let (zig_cpu, cc_arch) = if !x86 {
        if flags.contains("target-cpu=native") {
            ("native", "-mcpu=native")
        } else {
            ("baseline", "-mcpu=baseline")
        }
    } else if flags.contains("target-cpu=native") {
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

    // (Each build names its symbols after the CPU it is for.)
    let zig_builds: Vec<(&str, String)> = if x86 {
        vec![
            ("_avx2", format!("{zig_cpu}+avx2")),
            ("_sse41", "x86_64_v2".to_string()),
            ("_port", "baseline".to_string()),
        ]
    } else {
        vec![("_port", zig_cpu.to_string())]
    };
    let zig_jobs = ZIG_TWICE
        .iter()
        .flat_map(|n| zig_builds.iter().map(move |b| (*n, b.0, b.1.clone())))
        .chain(ZIG_PORT.iter().map(|n| (*n, "_port", zig_cpu.to_string())));
    for (n, suffix, cpu) in zig_jobs {
        {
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
        if x86 {
            c(n, "_avx2", &["-DWIDE", "-mavx2"]);
            c(n, "_sse41", &["-msse4.1"]);
        }
        c(n, "_port", &["-DPORT"]);
    }
    for n in C_X86.iter().filter(|_| x86) {
        c(n, "", &[]);
    }

    // Fortran, only arithmetic on arrays: nothing of its run-time library.
    let base: &[&str] = if x86 { &["-msse4.1"] } else { &[] };
    let once = FORTRAN.map(|n| (n, vec![("", base)]));
    let twice = FORTRAN_TWICE.map(|n| {
        let port = ("_port", &["-DPORT"][..]);
        (
            n,
            if x86 {
                vec![
                    ("_avx2", &["-DWIDE", "-mavx2", "-mtune=haswell"][..]),
                    ("_sse41", &["-msse4.1"]),
                    port,
                ]
            } else {
                vec![port]
            },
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
    for name in ASM.iter().filter(|_| x86) {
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
