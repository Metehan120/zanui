//! Checks that every language pack has the same, valid keys.
use std::{collections::BTreeMap, fs};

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

    for key in english.keys() {
        let mut bytes = key.bytes();
        assert!(
            bytes.next().is_some_and(|b| b.is_ascii_lowercase())
                && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "invalid language key {key:?}"
        );
    }
}
