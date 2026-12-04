fn main() {
    // init_script.rs embeds the bundled bridge; name the command when it is missing.
    let bridge = std::path::Path::new("../packages/tauri-bridge/dist/bridge.iife.js");
    println!("cargo:rerun-if-changed={}", bridge.display());
    if !bridge.exists() {
        panic!(
            "{} is missing: run `pnpm run bridge:build` first",
            bridge.display()
        );
    }
    tauri_build::build()
}
