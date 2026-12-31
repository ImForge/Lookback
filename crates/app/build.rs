//! Adds the icon and version details that Windows shows for the program.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/lookback.ico");
    // This needs Windows' own tools. Checking the code from another system
    // works without it.
    if cfg!(windows) {
        winresource::WindowsResource::new()
            .set_icon("assets/lookback.ico")
            .set("ProductName", "Lookback")
            .set("FileDescription", "Lookback")
            .set("LegalCopyright", "MIT licence")
            .compile()?;
    }
    Ok(())
}
