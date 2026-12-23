fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // The window server refuses input from processes without this section before anyone has logged in.
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__CGPreLoginApp,__cgpreloginapp,/dev/null"
        );
    }
    println!("cargo:rerun-if-changed=build.rs");
}
