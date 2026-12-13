fn main() {
    // Common Controls v6 is required: without it the exe fails at load with
    // "TaskDialogIndirect not found" once the tray crates are linked.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("TimeTracker"))
            .expect("embed the Windows manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
