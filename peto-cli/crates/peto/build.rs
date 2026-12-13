//! Embeds the licences of the crates in a release. `scripts/build-release.mjs` writes them and names the file.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=PETO_NOTICES");
    let text = env::var_os("PETO_NOTICES").map(|path| {
        println!("cargo:rerun-if-changed={}", path.to_string_lossy());
        fs::read_to_string(path).expect("PETO_NOTICES")
    });
    let to = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("notices.txt");
    fs::write(to, text.unwrap_or_else(|| "Development build without collected licences.\n".into())).expect("notices");
}
