//! The installer, with a cargo and a computer that are not real.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use headland_speech::fake::TempFolder;

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

/// Wherever cargo is told to build, an old program must not be installed.
#[test]
fn installs_the_program_it_has_just_built() {
    // The installer runs a "local.env" that it finds here.
    let folder = TempFolder::new();
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(folder.join("target/release")).unwrap();
    std::fs::write(folder.join("target/release/headland-shell"), "old").unwrap();
    for part in ["tools", "system", "crates/shell/font"] {
        let place = folder.join(part);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        let copied = Command::new("cp")
            .arg("-r")
            .arg(repository.join(part))
            .arg(place)
            .status();
        assert!(copied.unwrap().success());
    }
    // In place of the real one: no need for a compiler.
    script(
        &folder.join("tools/debian-13.sh"),
        "#!/bin/sh\nexec \"$@\"\n",
    );
    script(
        &folder.join("cargo"),
        "#!/bin/sh
folder=${CARGO_TARGET_DIR:-${CARGO_BUILD_TARGET_DIR:-target}}
while [ $# -gt 0 ]; do
    [ \"$1\" != --target-dir ] || folder=$2
    shift
done
mkdir -p \"$folder/release\"
echo new > \"$folder/release/headland-shell\"
",
    );
    script(&folder.join("ssh"), "#!/bin/sh\ncat > \"${0%/*}/sent\"\n");

    let path = format!("{}:{}", folder.display(), std::env::var("PATH").unwrap());
    let status = Command::new(folder.join("tools/install.sh"))
        .env("PATH", path)
        .env("HEADLAND_TARGET", "nobody@nowhere")
        .env("HEADLAND_SSH", folder.join("ssh"))
        .env("CARGO_BUILD_TARGET_DIR", folder.join("elsewhere"))
        .env_remove("CARGO_TARGET_DIR")
        .stdout(Stdio::null())
        .status();
    assert!(status.unwrap().success());

    // The files follow the script, packed with gzip.
    let sent = std::fs::read(folder.join("sent")).unwrap();
    let start = sent
        .windows(3)
        .position(|bytes| bytes == [0x1f, 0x8b, 8])
        .unwrap();
    std::fs::write(folder.join("files"), &sent[start..]).unwrap();
    let installed = |file: &str| {
        let mut tar = Command::new("tar");
        tar.arg("-xzOf").arg(folder.join("files")).arg(file);
        tar.output().unwrap().stdout
    };
    assert_eq!(installed("./usr/lib/headland/headland-shell"), b"new\n");
    let license = std::fs::read(repository.join("crates/shell/font/OFL.TXT")).unwrap();
    let place = "./usr/share/doc/headland/letters-license.txt";
    assert_eq!(installed(place), license);
}
