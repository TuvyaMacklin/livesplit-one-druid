extern crate embed_resource;

fn main() {
    for path in [
        "src",
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "README.md",
        "resources.rc",
        ".git/HEAD",
        ".git/refs/heads",
        ".git/index",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let revision = std::process::Command::new("git")
        .args(["describe", "--always", "--dirty", "--abbrev=12"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=LIVESPLIT_REVISION={}", revision.trim());

    embed_resource::compile("resources.rc", embed_resource::NONE)
        .manifest_optional()
        .ok();
}
