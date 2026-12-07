// TvC Ember Setup's build: the TvC brand pictures come from the launcher's own (app/ui/brand/tvc), copied next to the
// page so the one exe carries them; the version is the release's (TVC_EMBER_SETUP_VERSION) when the release script
// builds it.
use std::path::Path;

fn main() {
    let brand = Path::new("../ui/brand/tvc");
    let out = Path::new("ui/brand");
    std::fs::create_dir_all(out).expect("ui/brand");
    for f in ["tvc-ember-icon.png", "tvc-ember-logo.png", "tvc-ember-hero.png", "tvc-ember-mark.png"] {
        let (from, to) = (brand.join(f), out.join(f));
        println!("cargo:rerun-if-changed={}", from.display());
        let same = std::fs::read(&from).ok() == std::fs::read(&to).ok();
        if !same {
            std::fs::copy(&from, &to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
        }
    }
    println!("cargo:rerun-if-env-changed=TVC_EMBER_SETUP_VERSION");
    let v = std::env::var("TVC_EMBER_SETUP_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap());
    println!("cargo:rustc-env=TVC_EMBER_SETUP_VERSION={v}");
    tauri_build::build()
}
