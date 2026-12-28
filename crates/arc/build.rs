use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-env-changed=ARC_RELEASE");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    if env::var_os("ARC_RELEASE").is_some() {
        println!("cargo:rustc-env=ARC_VERSION={version}");
        return;
    }
    let mut files = Vec::new();
    for root in ["src", "../ash/src", "../ard/src"] {
        println!("cargo:rerun-if-changed={root}");
        collect(Path::new(root), &mut files);
    }
    files.push("../../Cargo.lock".into());
    files.sort();
    let mut sum: u64 = 0xcbf2_9ce4_8422_2325;
    for file in files {
        let text = fs::read(&file).unwrap_or_default();
        let name = file.to_string_lossy().replace('\\', "/").into_bytes();
        for byte in name.iter().chain([&0]).chain(&text) {
            sum = (sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    let sum = (sum ^ (sum >> 32)) as u32;
    println!("cargo:rustc-env=ARC_VERSION={version}-dev.{sum:08x}");
}

fn collect(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        match path.is_dir() {
            true => collect(&path, files),
            false => files.push(path),
        }
    }
}
