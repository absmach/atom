fn main() {
    // Only these commands are callable from the window, and only as the
    // capability in capabilities/ allows.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "open_project",
            "prefs_load",
            "prefs_save",
            "agent_start",
            "agent_write",
            "agent_resize",
            "agent_stop",
        ]),
    ))
    .expect("tauri build");
}
