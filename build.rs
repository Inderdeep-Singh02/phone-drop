fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/PhoneDrop.manifest");
    // One of its functions, which encryption needs, is really in CRYPTBASE.DLL, and Windows would look for that
    // next to this program first. Loaded when it's needed, it follows host::trust_only_windows.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:advapi32.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // The icon and name Windows shows in Explorer and Task Manager.
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set("FileDescription", "Phone Drop");
    res.set("ProductName", "Phone Drop");
    res.set_manifest_file("assets/PhoneDrop.manifest");
    res.compile().expect("failed to embed icon");
}
