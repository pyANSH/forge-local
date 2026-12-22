//! Gives the program its icon and name in Windows.

fn main() {
    println!("cargo:rerun-if-changed=../icons/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../icons/icon.ico")
        .set("ProductName", "Forge")
        .set("FileDescription", "Forge")
        .compile()
        .expect("the icon couldn't be put in the program");
}
