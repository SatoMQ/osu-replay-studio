fn main() {
    // A clean checkout can run Rust tests without a .NET SDK. The production
    // hook publishes the complete directory before Tauri bundles resources.
    std::fs::create_dir_all("gameplay").expect("gameplay resource directory");
    tauri_build::build()
}
