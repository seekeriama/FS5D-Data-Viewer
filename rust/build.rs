// Windows: put the FS5D icon and version info into the .exe
fn main() {
    println!("cargo:rerun-if-changed=../static/fs5d.ico");
    // Linux: the GPU build needs libwebgpu_dawn.so next to the program; look for it there, not only in the system paths
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../static/fs5d.ico");
        r.set("ProductName", "FS5D Data Viewer");
        r.set("FileDescription", "FS5D Data Viewer");
        if let Err(e) = r.compile() {
            println!("cargo:warning=could not embed the icon: {}", e);
        }
    }
}
