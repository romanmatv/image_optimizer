fn main() {
    println!("cargo:rerun-if-changed=app.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("app.ico")
            .set("ProductName", "Image Compressor")
            .set("FileDescription", "Image Compressor")
            .compile()
            .expect("не удалось встроить ресурсы приложения");
    }
}
