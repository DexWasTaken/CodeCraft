//! Gives the Windows exe its icon, name and version.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../../assets/icon/icon.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let mut exe = winresource::WindowsResource::new();
        exe.set_icon("../../assets/icon/icon.ico")
            .set("ProductName", "CodeCraft")
            .set("FileDescription", "CodeCraft");
        exe.compile()?;
    }
    Ok(())
}
