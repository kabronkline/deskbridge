fn main() {
    #[cfg(target_os = "windows")]
    {
        let features = std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
        let profile = std::env::var("PROFILE").unwrap_or_default();
        if profile == "release" && !features.split(',').any(|f| f.trim() == "crt-static") {
            println!(
                "cargo:warning=Building Windows release without +crt-static; clean Windows hosts may lack VCRUNTIME140.dll"
            );
        }
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "DeskBridge");
        res.set("CompanyName", "Kabron Kline");
        res.set("FileDescription", "DeskBridge Remote Desktop Support");
        res.set("InternalName", "DeskBridge");
        res.set("OriginalFilename", "DeskBridge.exe");
        res.set("LegalCopyright", "Copyright © Kabron Kline");
        res.set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#,
        );
        res.compile().expect("Failed to compile Windows resources");
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        use std::path::PathBuf;
        use std::process::Command;

        println!("cargo:rerun-if-changed=mac/StoreKitBridge.swift");
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
        let lib_path = out_dir.join("libdeskbridge_storekit.a");

        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64",
            Ok("x86_64") => "x86_64",
            other => panic!("Unsupported macOS target arch: {other:?}"),
        };

        let sdk_out = Command::new("xcrun")
            .args(["--show-sdk-path"])
            .output()
            .expect("Failed to execute xcrun --show-sdk-path");
        assert!(sdk_out.status.success(), "xcrun --show-sdk-path failed");
        let sdk_path = String::from_utf8(sdk_out.stdout)
            .expect("Invalid UTF-8 SDK path")
            .trim()
            .to_string();

        let target_triple = format!("{arch}-apple-macosx12.0");
        let status = Command::new("swiftc")
            .args([
                "-emit-library",
                "-static",
                "-parse-as-library",
                "-O",
                "-target",
                &target_triple,
                "-sdk",
                &sdk_path,
                "-o",
                lib_path.to_str().expect("UTF-8 lib path"),
                "mac/StoreKitBridge.swift",
            ])
            .status()
            .expect("Failed to invoke swiftc for StoreKitBridge.swift");
        assert!(status.success(), "swiftc failed compiling StoreKitBridge.swift for {target_triple}");

        let swiftc_out = Command::new("xcrun")
            .args(["--find", "swiftc"])
            .output()
            .expect("Failed to execute xcrun --find swiftc");
        assert!(swiftc_out.status.success(), "xcrun --find swiftc failed");
        let swiftc_path = PathBuf::from(
            String::from_utf8(swiftc_out.stdout)
                .expect("Invalid UTF-8 swiftc path")
                .trim(),
        );
        let toolchain_swift_lib = swiftc_path
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("lib").join("swift").join("macosx"))
            .expect("Failed to resolve Swift toolchain lib dir");

        println!("cargo:rustc-link-search=native={}", out_dir.display());
        println!("cargo:rustc-link-lib=static=deskbridge_storekit");
        println!("cargo:rustc-link-search=native={}", toolchain_swift_lib.display());
        println!("cargo:rustc-link-search=native=/usr/lib/swift");
        println!("cargo:rustc-link-search=native={sdk_path}/usr/lib/swift");
        println!("cargo:rustc-link-lib=framework=StoreKit");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
