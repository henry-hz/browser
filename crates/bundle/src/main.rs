//! `cargo run -p bundle` → target/bundle/safe-browser + CEF runtime files.
//! `cargo run -p bundle -- --release` → target/bundle-release/ (kept apart, so packaging
//! a release never replaces the development copy, which may be running).

fn main() {
    let release = std::env::args().any(|a| a == "--release");
    let dir = if release { "../../target/bundle-release" } else { "../../target/bundle" };
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    match cef::build_util::linux::build_bundle(&out, "safe-browser", release) {
        Ok(path) => println!("Run the browser with: {}", path.display()),
        Err(e) => {
            eprintln!("bundling failed: {e}");
            std::process::exit(1);
        }
    }
}
