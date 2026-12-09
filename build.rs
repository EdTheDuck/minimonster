// Embeds the app icon (resource 1, also used by the tray) and version info in the exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("FileDescription", "MiniMonster desktop pet")
            .set("ProductName", "MiniMonster")
            .compile()
            .expect("embedding the icon needs rc.exe from the Windows SDK");
    }
}
