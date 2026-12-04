fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../preview/motor-pc.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("../preview/motor-pc.ico")
            .compile()?;
    }
    Ok(())
}
