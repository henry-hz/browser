//! `cargo run -p bundle` → target/bundle/safe-browser + CEF runtime files.
//! `cargo run -p bundle -- --release` → target/bundle-release/ (kept apart, so packaging
//! a release never replaces the development copy, which may be running).

fn main() {
    let release = std::env::args().any(|a| a == "--release");
    let dir = if release { "../../target/bundle-release" } else { "../../target/bundle" };
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    match build(&out, release) {
        Ok(path) => println!("Run the browser with: {}", path.display()),
        Err(e) => {
            eprintln!("bundling failed: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(target_os = "linux")]
fn build(out: &std::path::Path, release: bool) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    Ok(cef::build_util::linux::build_bundle(out, "safe-browser", release)?)
}

/// `safe-browser.app` with the CEF framework and the helper apps. The helpers
/// run the same executable as the browser.
#[cfg(target_os = "macos")]
fn build(out: &std::path::Path, release: bool) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    use cef::build_util::{mac, metadata};

    let mut cargo = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cargo.args(["build", "--bin", "safe-browser"]);
    if release {
        cargo.arg("--release");
    }
    if !cargo.status()?.success() {
        return Err("cargo build failed".into());
    }
    let target = metadata::get_cargo_metadata()?
        .target_directory()
        .join(if release { "release" } else { "debug" });
    let info = mac::BundleInfo::new(
        "Safe Browser",
        "org.safebrowser.browser",
        "Safe Browser",
        "English",
        env!("CARGO_PKG_VERSION").parse()?,
    );
    Ok(mac::bundle(out, &target, "safe-browser", "safe-browser", None, info)?)
}
