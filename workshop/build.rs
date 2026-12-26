fn main() {
    println!("cargo:rerun-if-changed=../app.manifest");
    println!("cargo:rerun-if-changed=../Drift.ico");
    println!("cargo:rerun-if-changed=workshop.rc");
    let obj = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("icon.o");
    assert!(std::process::Command::new("windres")
        .args(["workshop.rc", "-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-arg={}", obj.display());
}
