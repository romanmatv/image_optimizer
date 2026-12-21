fn main() {
    println!("cargo:rerun-if-changed=app.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("app.ico")
            .set("ProductName", "Компрессор изображений")
            .set("FileDescription", "Компрессор изображений")
            .compile()
            .expect("не удалось встроить ресурсы приложения");
    }
}
