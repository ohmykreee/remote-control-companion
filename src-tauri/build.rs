use std::hash::{Hash, Hasher};

fn main() {
    // tauri-build does not watch the icon files, so without these directives a regenerated
    // icon keeps the stale Windows resource / window icon embedded in the binary.
    let mut icon_hash = std::collections::hash_map::DefaultHasher::new();
    for path in ["icons/icon.ico", "icons/icon.png"] {
        println!("cargo:rerun-if-changed={path}");
        if let Ok(bytes) = std::fs::read(path) {
            bytes.hash(&mut icon_hash);
        }
    }
    println!("cargo:rustc-env=DSH_ICON_HASH={:x}", icon_hash.finish());

    tauri_build::build()
}
