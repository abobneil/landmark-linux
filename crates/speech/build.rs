//! Says where the C libraries are that become part of the program.

fn main() {
    println!("cargo::rerun-if-env-changed=HEADLAND_LIBRARIES");
    let Ok(folder) = std::env::var("HEADLAND_LIBRARIES") else {
        println!("cargo::error=run cargo through tools/debian-13.sh, which makes the libraries");
        return;
    };
    println!("cargo::rerun-if-changed={folder}");
    println!("cargo::rustc-link-search=native={folder}");
}
