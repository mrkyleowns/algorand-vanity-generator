//! Compiles the Falcon library in `vendor/falcon`, which makes the keys of Falcon-1024 accounts.
//!
//! Also compiles the GPU code in `src/kernel.cu` and `src/falcon.cu`, each with `src/common.cu` in
//! front, to `.ptx.gz` files, which are built into the programs. Those files are kept with the
//! source code and only made again when the GPU code changes, so the NVIDIA CUDA Toolkit is needed
//! to change the GPU code, but not to build or run the programs.

use std::{
    fs::{self, File},
    io::{BufReader, Write},
};

use cudarc::nvrtc::{compile_ptx_with_opts, CompileOptions};
use flate2::{bufread::GzDecoder, Compression, GzBuilder};
use num_bigint::BigUint;
use sha2::{Digest, Sha256};

const COMMON: &str = "src/common.cu";
const PROGRAMS: [&str; 2] = ["src/kernel", "src/falcon"];

/// The oldest cards that can run the code: the RTX 30 series. Newer ones run it too, and at
/// full speed, because the driver translates it for the card. Code for a newer card would not
/// load on an older one.
const ARCH: &str = "compute_80";
/// The first PTX version that knows these cards. The compiler asks for the newest version, and
/// with it for a recent driver, but the code uses nothing that needs one.
const PTX_VERSION: &str = ".version 7.0";

/// SHA-512/256 initial hash values (FIPS 180-4)
const IV256: [u64; 8] = [
    0x22312194FC2BF72C, 0x9F555FA3C84C64C2, 0x2393B86B6F53B151, 0x963877195940EABD,
    0x96283EE2A88EFFE3, 0xBE5E1E2553863992, 0x2B0199FC2C85B8AA, 0x0EB72DDC81C52CA2,
];

fn first_primes(n: usize) -> Vec<u32> {
    (2u32..).filter(|c| (2..*c).all(|p| c % p != 0)).take(n).collect()
}

/// SHA-512 round constants and IV, derived from their definition (fractional parts of
/// cube/square roots of primes) so there is no table to mistype.
fn sha512_constants() -> (Vec<u64>, Vec<u64>) {
    let primes = first_primes(80);
    let k = primes.iter().map(|&p| (BigUint::from(p) << 192u32).cbrt().to_u64_digits()[0]).collect();
    let iv = primes[..8].iter().map(|&p| (BigUint::from(p) << 128u32).sqrt().to_u64_digits()[0]).collect();
    (k, iv)
}

fn gpu_source(program: &str) -> String {
    let (k, iv512) = sha512_constants();
    let list = |v: &[u64]| v.iter().map(|x| format!("0x{x:016x}ULL")).collect::<Vec<_>>().join(",");
    let read = |file: &str| fs::read_to_string(file).unwrap_or_else(|e| panic!("{file} can be read: {e}"));
    [read(COMMON), read(&format!("{program}.cu"))]
        .concat()
        .replace('\r', "")
        .replace("@K512@", &list(&k))
        .replace("@IV512@", &list(&iv512))
        .replace("@IV256@", &list(&IV256))
}

fn compile(source: &str) -> Result<String, String> {
    #[cfg(windows)]
    // Sound: this is NVIDIA's own library, which cudarc is about to load anyway
    unsafe { libloading::Library::new("nvrtc64_120_0.dll") }
        .map_err(|_| "this needs the NVIDIA CUDA Toolkit 12 (https://developer.nvidia.com/cuda-downloads)")?;
    let options = CompileOptions { arch: Some(ARCH), ..Default::default() };
    let ptx = compile_ptx_with_opts(source, options).map_err(|e| format!("{e:?}"))?.to_src();
    let version = ptx.lines().find(|l| l.starts_with(".version ")).ok_or("the result has no version")?;
    Ok(ptx.replacen(version, PTX_VERSION, 1))
}

/// The Falcon library that Algorand uses, unchanged: https://github.com/algorand/falcon, version
/// 0.2.0. Its settings in `config.h` decide which key a seed gives, so they must stay as they are.
fn compile_falcon() {
    const PARTS: [&str; 10] =
        ["codec", "common", "falcon", "fft", "fpr", "keygen", "rng", "shake", "sign", "vrfy"];
    println!("cargo:rerun-if-changed=vendor/falcon");
    cc::Build::new()
        .files(PARTS.map(|p| format!("vendor/falcon/{p}.c")))
        // Making a key takes a few hundredths of a second, and seconds without optimisation
        .opt_level(3)
        .warnings(false)
        .compile("falcon");
}

/// Make the `.ptx.gz` file of a program, unless it is there already
fn update(program: &str) {
    let (code, compiled) = (format!("{program}.cu"), format!("{program}.ptx.gz"));
    for file in [&code, &compiled] {
        println!("cargo:rerun-if-changed={file}");
    }
    let source = gpu_source(program);
    // Stored in the compressed file, to recognise what it was made from
    let id: String = Sha256::digest(format!("{ARCH} {PTX_VERSION}\n{source}")).iter().map(|b| format!("{b:02x}")).collect();
    let made_from = File::open(&compiled).ok().and_then(|f| GzDecoder::new(BufReader::new(f)).header()?.comment().map(<[u8]>::to_vec));
    if made_from.as_deref() == Some(id.as_bytes()) {
        return;
    }
    let ptx = compile(&source).unwrap_or_else(|e| {
        eprintln!("{code} or {COMMON} has changed and could not be compiled: {e}");
        std::process::exit(1);
    });
    let mut file = GzBuilder::new().comment(id).write(Vec::new(), Compression::best());
    file.write_all(ptx.as_bytes()).expect("writing to memory");
    fs::write(&compiled, file.finish().expect("writing to memory")).unwrap_or_else(|e| panic!("{compiled} can be written: {e}"));
}

fn main() {
    compile_falcon();
    for file in ["build.rs", COMMON] {
        println!("cargo:rerun-if-changed={file}");
    }
    for program in PROGRAMS {
        update(program);
    }
}
