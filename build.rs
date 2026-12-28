fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/mylabs.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/mylabs.ico");
        res.set("ProductName", "SkinLabs");
        res.set("FileDescription", "SkinLabs — skins customizadas para League of Legends");
        // SkinLabs always runs as administrator. Not while it is developed: tests and `cargo run` would need it too.
        if std::env::var("PROFILE").as_deref() == Ok("release") {
            res.set_manifest(
                r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>"#,
            );
        }
        res.compile().expect("failed to embed Windows icon resource");
    }
}
