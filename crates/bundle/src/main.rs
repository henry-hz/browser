//! `cargo run -p bundle [-- --release]` → target/bundle/safe-browser + CEF runtime files.

fn main() {
    let release = std::env::args().any(|a| a == "--release");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/bundle");
    match cef::build_util::linux::build_bundle(&out, "safe-browser", release) {
        Ok(path) => println!("Run the browser with: {}", path.display()),
        Err(e) => {
            eprintln!("bundling failed: {e}");
            std::process::exit(1);
        }
    }
}
