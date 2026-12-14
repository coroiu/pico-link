//! Writes the direction A fixtures, one per mockup, at 1x:
//! `cargo run --example field_screenshots -p pico-link-core -- field-screenshots`
//! then review them with `tools/field_compare.py`.

#[path = "../tests/support/field_scenes.rs"]
mod field_scenes;

use std::path::PathBuf;

fn main() {
    let out: PathBuf = std::env::args().nth(1).map_or_else(|| std::env::temp_dir().join("pico-link-field-screenshots"), PathBuf::from);
    field_scenes::generate(&out);
    println!("wrote {}", out.display());
}
