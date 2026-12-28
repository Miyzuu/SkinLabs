fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/magnolia.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/magnolia.ico");
        res.set("ProductName", "SkinLabs");
        res.set("FileDescription", "SkinLabs — skins customizadas para League of Legends");
        res.compile().expect("failed to embed Windows icon resource");
    }
}
