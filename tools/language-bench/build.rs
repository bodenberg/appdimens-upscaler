use std::process::Command;

fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let run = |cmd: &str, args: &[&str]| {
        assert!(Command::new(cmd).args(args).status().expect(cmd).success(), "{cmd} failed");
    };
    let path = |name: &str| format!("{out}/{name}");
    // Some systems let the C compiler fuse a multiplication and an addition, which rounds
    // once instead of twice and changes the result.
    run("cc", &["-O3", "-mavx2", "-ffp-contract=off", "-c", "kernels.c", "-o", &path("c.o")]);
    run("nasm", &["-felf64", "kernels.asm", "-o", &path("asm.o")]);
    println!("cargo:rustc-link-arg={}", path("c.o"));
    println!("cargo:rustc-link-arg={}", path("asm.o"));
    println!("cargo:rerun-if-changed=kernels.c");
    println!("cargo:rerun-if-changed=kernels.asm");
}
