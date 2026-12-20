#[path = "src/icon.rs"]
mod icon;

fn main() {
    println!("cargo:rerun-if-env-changed=NOTEVIBE_BUILD_VERSION");
    let version = std::env::var("NOTEVIBE_BUILD_VERSION")
        .unwrap_or_else(|_| std::env::var("CARGO_PKG_VERSION").expect("Cargo sets the package version"));
    println!("cargo:rustc-env=NOTEVIBE_BUILD_VERSION={version}");
    println!("cargo:rerun-if-changed=src/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    let icon_path = out.join("notevibe.ico");
    let mut directory = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16, 24, 32, 48, 64, 128, 256] {
        let image = ico::IconImage::from_rgba_data(size, size, icon::rgba(size));
        directory.add_entry(ico::IconDirEntry::encode(&image).expect("encode app icon"));
    }
    directory
        .write(std::fs::File::create(&icon_path).expect("create app icon"))
        .expect("write app icon");

    let resource_path = out.join("notevibe.rc");
    let escaped_path = icon_path.to_string_lossy().replace('\\', "\\\\");
    std::fs::write(&resource_path, format!("1 ICON \"{escaped_path}\"\n"))
        .expect("write app icon resource");
    embed_resource::compile(&resource_path, embed_resource::NONE)
        .manifest_required()
        .expect("embed app icon in executable");
}
