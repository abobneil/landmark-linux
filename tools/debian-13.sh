#!/bin/bash
# Runs a command in a small Debian 13 tree with the compiler and libraries
# that Headland needs. For computers that have apt and bubblewrap but run
# another system or have no compiler. Needs Rust from rustup, and no root.
#
#   tools/debian-13.sh cargo test
#
# The tree and the build output go to HEADLAND_BUILD_DIR (~/.cache/headland-build
# if not set). Delete that folder to start again. It must belong to you and be
# closed to everyone else: what is built with it runs as a system service.
set -euo pipefail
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
target=${CARGO_TARGET_DIR:-$build/target}
tree=$build/debian-13
packages="bash coreutils gcc pkgconf libc6-dev libasound2-dev libespeak-ng-dev espeak-ng-data"

if [ ! -e "$tree/ready" ]; then
    rm -rf "$tree"
    mkdir -p "$tree"/{root,keys,apt/{lists,archives}/partial,apt/etc/{apt.conf,preferences}.d}
    touch "$tree/apt/status"
    # Debian's signing keys, from this system or from its own signed archive.
    keys=/usr/share/keyrings/debian-archive-keyring.gpg
    if [ ! -e $keys ]; then
        (cd "$tree/keys" && apt-get download -q debian-archive-keyring && dpkg-deb -x ./*.deb .)
        keys=$tree/keys$keys
    fi
    echo "deb [arch=amd64 signed-by=$keys] http://deb.debian.org/debian trixie main" \
        > "$tree/apt/etc/sources.list"
    cat > "$tree/apt/apt.conf" << CONF
Dir::State "$tree/apt"; Dir::State::status "$tree/apt/status";
Dir::Cache "$tree/apt"; Dir::Etc "$tree/apt/etc"; Dir::Etc::sourceparts "-";
APT::Architecture "amd64"; APT::Architectures "amd64"; APT::Install-Recommends "false";
CONF
    export APT_CONFIG=$tree/apt/apt.conf
    apt-get update -q
    # shellcheck disable=SC2086
    apt-get install -yq --download-only $packages
    for package in "$tree"/apt/archives/*.deb; do
        dpkg-deb --fsys-tarfile "$package" | tar -x --keep-directory-symlink -C "$tree/root"
    done
    # Links that the packages' install scripts would make, and mount points.
    ln -sf gcc "$tree/root/usr/bin/cc"
    ln -sf bash "$tree/root/usr/bin/sh"
    touch "$tree/root/etc/resolv.conf"
    mkdir -p "$tree/root/etc/ssl"
    touch "$tree/ready"
fi

mkdir -p "$build/tmp" "$target" "$HOME/.cargo"
# In a git worktree the repository itself is somewhere else.
git=$(cd "$source" && git rev-parse --path-format=absolute --git-common-dir)
exec bwrap --die-with-parent --unshare-user --unshare-ipc \
    --ro-bind "$tree/root/usr" /usr --ro-bind "$tree/root/etc" /etc \
    --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
    --ro-bind /etc/resolv.conf /etc/resolv.conf --ro-bind /etc/ssl /etc/ssl \
    --dev /dev --proc /proc --tmpfs /tmp \
    --ro-bind "$git" "$git" --bind "$source" "$source" --bind "$build" "$build" \
    --bind "$target" "$target" \
    --bind "$HOME/.cargo" "$HOME/.cargo" --ro-bind "$HOME/.rustup" "$HOME/.rustup" \
    --setenv PATH "$HOME/.cargo/bin:/usr/bin" \
    --setenv CARGO_TARGET_DIR "$target" --setenv TMPDIR "$build/tmp" \
    --chdir "$PWD" "$@"
