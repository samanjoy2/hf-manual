fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build/app-icon-v2.ico");
    winresource::WindowsResource::new()
        .set_icon("build/app-icon-v2.ico")
        .set("ProductName", "HF Access Desk")
        .set("FileDescription", "HF Access Desk")
        .compile()
}
