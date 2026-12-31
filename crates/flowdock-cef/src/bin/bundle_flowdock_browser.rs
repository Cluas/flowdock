#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use cef::build_util::mac::{BundleInfo, build_bundle};
    use semver::Version;
    use std::path::PathBuf;

    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dist"));
    std::fs::create_dir_all(&out_dir)?;

    let info = BundleInfo {
        name: "FlowDockBrowser".to_string(),
        identifier: "com.flowdock.browser".to_string(),
        display_name: "FlowDock Browser".to_string(),
        development_region: "English".to_string(),
        version: Version::parse(env!("CARGO_PKG_VERSION"))?,
    };

    let bundle = build_bundle(&out_dir, "flowdock-browser", info)?;
    println!("Bundled CEF app at {}", bundle.display());
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("bundle-flowdock-browser currently targets macOS");
}
