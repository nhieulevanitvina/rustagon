fn main() {
    println!("cargo:rerun-if-changed=assets/rustagon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/rustagon.ico");
        res.set("ProductName", "Rustagon");
        res.set("FileDescription", "Rustagon - Local PHP dev environment");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Không nhúng được icon: {e}");
        }
    }
}
