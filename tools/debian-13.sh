#!/bin/bash
# Runs a command with the compiler of Debian 13 and the libraries that Headland
# carries, both fetched from Debian. Needs apt and Rust, and no root.
#
#   tools/debian-13.sh cargo test
#
# They go to HEADLAND_BUILD_DIR (~/.cache/headland-build if not set). Delete
# that folder to start again. It must belong to you and be closed to everyone
# else: what is built with it runs as a system service.
#
# They are fetched again after a week, so that fixes from Debian reach Headland.
set -euo pipefail
# Two builds of the same code must be the same file, whatever language the
# computer is set to. The order of files in a library depends on it.
export LC_ALL=C
source=$(cd "$(dirname "$0")/.." && pwd)
build=${HEADLAND_BUILD_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/headland-build}
mkdir -p "$(dirname "$build")"
mkdir -m 700 "$build" 2> /dev/null || true
# Somebody else could have made the folder first and put a compiler in it.
if [ -L "$build" ] || [ ! -d "$build" ] || [ ! -O "$build" ] || [ "$(stat -c %a "$build")" != 700 ]; then
    echo "$build is not a folder that only you can open (mode 700, no link). Set HEADLAND_BUILD_DIR to one." >&2
    exit 1
fi
build=$(cd "$build" && pwd -P)
tree=$build/debian-13
made_by="$(cat "$source"/tools/{debian-13,libraries}.sh | sha256sum) $tree"

is_fresh() {
    [ "$(cat "$tree/made-by" 2> /dev/null)" = "$made_by" ] && [ -z "$(find "$tree/made-by" -mtime +7)" ]
}

make_tree() {
    new=$tree.new
    rm -rf "$new"
    mkdir -p "$new"/{root,bin,lib,keys,sources,apt/{lists,archives}/partial,apt/etc/{apt.conf,preferences}.d}
    touch "$new/apt/status"
    # Debian's signing keys, from this system or from its own signed archive.
    keys=/usr/share/keyrings/debian-archive-keyring.gpg
    if [ ! -e $keys ]; then
        (cd "$new/keys" && apt-get download -q debian-archive-keyring && dpkg-deb -x ./*.deb .)
        keys=$new/keys$keys
    fi
    # apt checks the signature of the package lists, and with them every file.
    for suite in "debian trixie" "debian trixie-updates" "debian-security trixie-security"; do
        echo "deb [arch=amd64 signed-by=$keys] http://deb.debian.org/$suite main"
        echo "deb-src [signed-by=$keys] http://deb.debian.org/$suite main"
    done > "$new/apt/etc/sources.list"
    cat > "$new/apt/apt.conf" << CONF
Dir::State "$new/apt"; Dir::State::status "$new/apt/status";
Dir::Cache "$new/apt"; Dir::Etc "$new/apt/etc"; Dir::Etc::sourceparts "-";
APT::Architecture "amd64"; APT::Architectures "amd64"; APT::Install-Recommends "false";
CONF
    export APT_CONFIG=$new/apt/apt.conf
    # Without the last it would carry on with a list missing, such as the one
    # with the security fixes.
    apt-get update -q --error-on=any
    apt-get install -yq --download-only gcc libc6-dev make patch bzip2 espeak-ng-data
    (cd "$new/sources" && apt-get source -q --download-only alsa-lib espeak-ng sonic)
    mkdir -p "$new"/root/usr/lib{,64}
    ln -s usr/lib usr/lib64 "$new/root/"
    for package in "$new"/apt/archives/*.deb; do
        dpkg-deb --fsys-tarfile "$package" | tar -x --keep-directory-symlink -C "$new/root"
    done
    # The compiler and the libraries it needs itself. The commands that start it
    # are written for the place where the tree will be, so it goes there first.
    rm -rf "$new/apt" "$tree"
    mv "$new" "$tree"
    local root=$tree/root library tool
    for library in isl mpc mpfr gmp bfd opcodes ctf sframe jansson zstd z bz2; do
        ln -s "$root"/usr/lib/x86_64-linux-gnu/lib$library[.-]*so* "$tree/lib/"
    done
    wrap() {
        echo "#!/bin/sh"
        echo "LD_LIBRARY_PATH='$tree/lib' exec '$root/usr/bin/'$2 \"\$@\""
    } > "$tree/bin/$1"
    wrap cc "x86_64-linux-gnu-gcc '--sysroot=$root' '-B$root/usr/bin/'"
    for tool in ar ranlib nm; do
        wrap $tool x86_64-linux-gnu-$tool
    done
    wrap bzip2 bzip2
    chmod +x "$tree"/bin/*
    ln -s cc "$tree/bin/gcc"
    ln -s ../root/usr/bin/{make,patch} "$tree/bin/"
    PATH=$tree/bin:$PATH bash "$source/tools/libraries.sh" "$tree"
    echo "$made_by" > "$tree/made-by"
}

# Commands may share the tree, but nobody may make it while another one uses it.
exec 9> "$build/lock"
while flock -s 9 && ! is_fresh; do
    flock 9
    is_fresh || (make_tree)
done
PATH=$tree/bin:$PATH HEADLAND_LIBRARIES=$tree/libraries exec "$@"
