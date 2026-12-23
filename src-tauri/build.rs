fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=src/tile.m");
        cc::Build::new()
            .file("src/tile.m")
            .flag("-fobjc-arc")
            .compile("tile");
    }
    tauri_build::build()
}
