//! Chooses the i18n tables that `src/i18n.rs` embeds: the Rust overlay
//! `tests/golden/expected-rust/i18n/<lang>.json` when it exists, otherwise the Python
//! fixture `tests/golden/expected/i18n/<lang>.json`.

use std::env;
use std::path::PathBuf;

fn main() {
    let golden = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../tests/golden");
    let overlay_dir = golden.join("expected-rust/i18n");
    println!("cargo::rerun-if-changed={}", overlay_dir.display());
    for lang in ["en", "de"] {
        let overlay = overlay_dir.join(format!("{lang}.json"));
        let python = golden.join(format!("expected/i18n/{lang}.json"));
        println!("cargo::rerun-if-changed={}", python.display());
        let table = if overlay.is_file() { overlay } else { python };
        println!(
            "cargo::rustc-env=TT_I18N_{}={}",
            lang.to_uppercase(),
            table.display()
        );
    }
}
