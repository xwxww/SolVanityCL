use std::{env, process::Command};
fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let cuda = env::var("CUDA_HOME").unwrap_or_else(|_| "/usr/local/cuda".to_owned());
    for path in [
        "port.py",
        "src/gpu.cu",
        "src/comb.cuh",
        "vendor/vanity/fe8.cuh",
        "core/opencl/kernel.cl",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=CUDA_HOME");
    assert!(Command::new("python3")
        .args(["port.py", &format!("{out}/port.cuh")])
        .status()
        .unwrap()
        .success());
    let mut nvcc = Command::new(format!("{cuda}/bin/nvcc"));
    if env::var_os("CARGO_FEATURE_COMB").is_some() {
        nvcc.arg("-DUSE_COMB");
    }
    assert!(nvcc
        .args([
            "-O3",
            "-arch=sm_120",
            "-std=c++20",
            "-maxrregcount=128",
            "-Xptxas=-v",
            "-Xcompiler=-fPIC",
            "-I",
            &out,
            "-c",
            "src/gpu.cu",
            "-o",
            &format!("{out}/gpu.o")
        ])
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-arg={out}/gpu.o");
    println!("cargo:rustc-link-search={cuda}/lib64");
    println!("cargo:rustc-link-arg=-lcudart");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{cuda}/lib64");
    println!("cargo:rustc-link-arg=-lstdc++");
    println!("cargo:rustc-link-arg=-lc");
    println!("cargo:rustc-link-lib=sodium");
    println!("cargo:rustc-link-lib=crypto");
}
