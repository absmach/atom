//! With `embed`, Studio's built pages go into the program: a list of their
//! paths and bytes in `OUT_DIR/pages.rs`. Pages of another version than this
//! crate's are refused here, not found out by whoever runs it.

use std::{env, fs, path::Path};

fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(&path, root, out);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((
                name,
                path.canonicalize().unwrap().to_string_lossy().into_owned(),
            ));
        }
    }
}

fn main() {
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("pages.rs");
    if env::var_os("CARGO_FEATURE_EMBED").is_none() {
        fs::write(out, "&[]").unwrap();
        return;
    }
    let dist = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../apps/studio/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    let index = fs::read_to_string(dist.join("index.html")).unwrap_or_else(|e| {
        panic!(
            "{}: {e}. Build Studio's pages first: pnpm --filter proton-studio-web build",
            dist.display()
        )
    });
    let ours = env::var("CARGO_PKG_VERSION").unwrap();
    let theirs = index
        .split("name=\"proton-version\" content=\"")
        .nth(1)
        .and_then(|s| s.split('"').next());
    if theirs != Some(ours.as_str()) {
        panic!(
            "Studio's pages in {} are version {}, this is {ours}: build them again with pnpm --filter proton-studio-web build",
            dist.display(),
            theirs.unwrap_or("unknown")
        );
    }
    let mut files = Vec::new();
    walk(&dist, &dist, &mut files);
    let mut code = String::from("&[\n");
    for (name, path) in files {
        code.push_str(&format!("    ({name:?}, include_bytes!({path:?})),\n"));
    }
    code.push(']');
    fs::write(out, code).unwrap();
}
