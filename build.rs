fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // The icon and name Windows shows in Explorer and Task Manager.
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set("FileDescription", "Phone Drop");
    res.set("ProductName", "Phone Drop");
    res.compile().expect("failed to embed icon");
}
