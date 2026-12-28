//! Joins the language files into one list, so that a new language is one new file and nothing else.

use std::{env, fs, path::Path};

fn main() {
    let all = env::var_os("CARGO_FEATURE_LANGUAGES").is_some();
    let mut files: Vec<_> = fs::read_dir("lang").expect("the lang folder").flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "json") && (all || p.file_stem().is_some_and(|s| s == "en")));
    files.sort();
    let packs: Vec<serde_json::Value> =
        files.iter().map(|p| serde_json::from_slice(&fs::read(p).expect("a language file")).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).collect();
    let out = Path::new(&env::var_os("OUT_DIR").expect("OUT_DIR")).join("languages.json");
    fs::write(out, serde_json::to_vec(&packs).expect("the languages")).expect("a place for the languages");
    println!("cargo:rerun-if-changed=lang");
}
