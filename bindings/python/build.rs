//! macOS links a Python extension only when told that Python's own functions come
//! from the process that loads it. maturin says so too; a plain `cargo build` or
//! `cargo test --workspace` needs it said here.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-cdylib=-undefined");
        println!("cargo:rustc-link-arg-cdylib=dynamic_lookup");
    }
}
