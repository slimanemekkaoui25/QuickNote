//! Gives the program its icon and the name Windows shows for it, on its notifications among others.

fn main() {
    println!("cargo:rerun-if-changed=quicknote.ico");
    println!("cargo:rerun-if-changed=quicknote.rc");
    // The version Windows shows must be the one the updates compare.
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let rc = std::fs::read_to_string("quicknote.rc").unwrap();
    let said = |line: &str| rc.contains(line);
    assert!(
        said(&format!("FILEVERSION {numbers},0")) && said(&format!("\"FileVersion\", \"{version}\"")),
        "quicknote.rc ne porte pas la version {version} de Cargo.toml"
    );
    embed_resource::compile("quicknote.rc", embed_resource::NONE).manifest_optional().unwrap();
}
