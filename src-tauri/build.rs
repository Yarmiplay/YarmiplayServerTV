fn main() {
    // Tauri's default Windows manifest asks for Common Controls v6 and leaves
    // out requestedExecutionLevel. Without that level, Windows installer
    // detection can treat a binary as a legacy setup program and show a UAC
    // prompt. asInvoker keeps the app, the test harnesses, and the examples
    // on the caller's token. The NSIS setup is a separate executable and still
    // asks for elevation when a real install needs it.
    let windows =
        tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows/app.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("failed to run tauri-build");
}
