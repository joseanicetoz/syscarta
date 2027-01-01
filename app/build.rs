//! Puts the icon and name into the Windows program file.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");
    // Only the real thing: other systems keep icons outside the program.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    winresource::WindowsResource::new()
        .set_icon("assets/icon/icon.ico")
        .set("ProductName", "Syscarta")
        .set("FileDescription", "Syscarta")
        .compile()
        .expect("the icon could not be added; the Windows SDK is needed");
}
