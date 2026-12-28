fn main() {
    println!("cargo:rerun-if-changed=build/app-icon-v2.ico");
    println!("cargo:rerun-if-changed=target/renderer");
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(
        tauri_build::WindowsAttributes::new().window_icon_path("build/app-icon-v2.ico"),
    ))
    .expect("could not build Tauri application resources");
}
