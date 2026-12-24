fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/deskside.ico")
        .set_manifest_file("assets/deskside.manifest")
        .set("ProductName", "Deskside")
        .set("FileDescription", "Deskside")
        .set("LegalCopyright", "MIT licence");
    resource.compile().expect("could not add the icon and version details");
    // Load system libraries only from Windows' own folder, never from the
    // Downloads folder this program usually sits in.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
