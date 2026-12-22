fn main() {
    println!("cargo:rerun-if-changed=app.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("app.ico")
            .set("ProductName", "Image Optimizer")
            .set("FileDescription", "Image Optimizer")
            .set("InternalName", "image_optimizer.exe")
            .set("LegalCopyright", "romanmatv")
            .set("LegalTrademark", "romanmatv")
            .set("CompanyName", "romanmatv")
            .set("Comments", "Image Optimizer")
            .set_version_info(winresource::VersionInfo::PRODUCTVERSION, 0x0001000000000000)
            .compile()
            .expect("не удалось встроить ресурсы приложения");
    }
}
