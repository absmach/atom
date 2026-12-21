use std::{env, fs, path::Path};

fn pages(dir: &Path) -> Vec<String> {
    let path = dir.join("meta.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let nav: serde_json::Value =
        serde_json::from_str(&source).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_value(nav["pages"].clone())
        .unwrap_or_else(|e| panic!("{}: expected a list of page names: {e}", path.display()))
}

fn main() {
    let docs = Path::new("../../../docs/content/docs");
    let mut entries = String::from("&[\n");
    let mut add = |slug: &str| {
        let file = docs.join(format!("{slug}.mdx"));
        println!("cargo:rerun-if-changed={}", file.display());
        let file = file
            .canonicalize()
            .unwrap_or_else(|e| panic!("{slug}: {e}"));
        entries.push_str(&format!("    ({slug:?}, include_str!({file:?})),\n"));
    };

    // Studio ships only the quick start and product guide, in site order.
    let root = pages(docs);
    for required in ["quickstart", "guide"] {
        assert!(
            root.iter().any(|s| s == required),
            "Missing {required} in docs/meta.json"
        );
    }
    for section in root {
        match section.as_str() {
            "quickstart" => add(&section),
            "guide" => {
                for chapter in pages(&docs.join("guide")) {
                    add(&format!("guide/{chapter}"));
                }
            }
            _ => {}
        }
    }
    entries.push(']');
    let out = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("guide.rs"), entries).expect("write Studio guide index");
}
