use std::fmt::Write as _;
use std::{collections::BTreeMap, env, fs, path::PathBuf};

fn main() {
    let packs = ["en", "tr", "ja"].map(|tag| {
        let path = format!("languages/{tag}.language");
        println!("cargo:rerun-if-changed={path}");
        let data = fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
        let messages: BTreeMap<String, String> =
            serde_json::from_str(&data).unwrap_or_else(|err| panic!("{path}: {err}"));
        (tag, messages)
    });
    let english = &packs[0].1;
    for (tag, messages) in &packs[1..] {
        for key in english.keys() {
            assert!(
                messages.contains_key(key),
                "{tag}.language is missing {key}"
            );
        }
        for key in messages.keys() {
            assert!(
                english.contains_key(key),
                "{tag}.language has unknown key {key}"
            );
        }
    }

    // Expand to literals so Rust can validate format arguments in every locale.
    let mut source = String::new();
    for key in english.keys() {
        let mut bytes = key.bytes();
        assert!(
            bytes.next().is_some_and(|b| b.is_ascii_lowercase())
                && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "invalid language key {key:?}"
        );
        // Keys used only by the yoru frontend are unused in the egui build.
        writeln!(source, "#[allow(unused_macros)]\nmacro_rules! {key} {{").unwrap();
        for (tag, messages) in &packs {
            writeln!(source, "    ({tag}) => {{ {:?} }};", messages[key]).unwrap();
        }
        writeln!(
            source,
            "}}\n#[allow(unused_imports)]\npub(in crate::frontend) use {key};"
        )
        .unwrap();
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    fs::write(output.join("language_packs.rs"), source).expect("write compiled language packs");
}
