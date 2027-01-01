#!/bin/bash
# Builds Headland's shell and installs it on a Debian 13 computer over SSH.
#
#   HEADLAND_TARGET=user@computer tools/install.sh
#   HEADLAND_TARGET=user@computer tools/install.sh --remove
#
# The user needs sudo without a password. The computer then starts straight
# into the shell on the first text console; Ctrl+Alt+F2 is still a login.
#
# Settings, from the environment or from the ignored file local.env:
#   HEADLAND_TARGET        where to install
#   HEADLAND_SSH           how to reach it, if not plain "ssh"
#   HEADLAND_CARGO         how to build, if not plain "cargo", for example
#                          "tools/debian-13.sh cargo"
# These are written to /etc/headland/shell.env on the computer, if set:
#   HEADLAND_AUDIO_DEVICE  ALSA device, such as plughw:0,3
#   HEADLAND_SPEECH_TRACE  record everything spoken and typed in this file
#   HEADLAND_SHUT_DOWN     "reboot" on a test machine that nobody can turn on
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -f local.env ]; then
    set -a; . ./local.env; set +a
fi
: "${HEADLAND_TARGET:?set HEADLAND_TARGET to user@computer}"
read -ra ssh <<< "${HEADLAND_SSH:-ssh}"
read -ra cargo <<< "${HEADLAND_CARGO:-cargo}"

if [ "${1:-}" = --remove ]; then
    "${ssh[@]}" "$HEADLAND_TARGET" sudo sh << 'REMOTE'
systemctl disable --now headland-shell.service
rm -rf /usr/lib/headland /etc/headland /run/headland
rm -f /usr/lib/systemd/system/headland-shell.service /usr/lib/sysusers.d/headland.conf \
    /usr/lib/sysctl.d/90-headland.conf /usr/lib/systemd/system.conf.d/90-headland.conf
systemctl unmask getty@tty1.service
systemctl daemon-reload
systemctl start getty@tty1.service
REMOTE
    exit
fi

# One folder for both ways of building. Otherwise an old program could be lying
# where this script looks, while the new one went somewhere else.
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target}
case $CARGO_TARGET_DIR in
    /*) ;;
    *) CARGO_TARGET_DIR=$PWD/$CARGO_TARGET_DIR ;;
esac
program=$CARGO_TARGET_DIR/release/headland-shell
rm -f "$program"
"${cargo[@]}" build --release --locked
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
cp -r system/. "$staging"
install "$program" "$staging/usr/lib/headland/"

# A program built on a newer system than Debian 13 would not start there.
needs=$(grep -ao 'GLIBC_2\.[0-9]*' "$staging/usr/lib/headland/headland-shell" | sort -Vu | tail -1)
if [ "$(printf '%s\n' "$needs" GLIBC_2.41 | sort -V | tail -1)" != GLIBC_2.41 ]; then
    echo "The program needs $needs, and Debian 13 has 2.41. Build it with tools/debian-13.sh." >&2
    exit 1
fi

mkdir -p "$staging/etc/headland"
for name in HEADLAND_AUDIO_DEVICE HEADLAND_SPEECH_TRACE HEADLAND_SHUT_DOWN; do
    if [ -n "${!name:-}" ]; then
        echo "$name=${!name}"
    fi
done > "$staging/etc/headland/shell.env"
# Not the rights that the files happen to have here.
chmod -R u=rwX,go=rX "$staging"
chmod 755 "$staging"/usr/lib/headland/*

# One connection carries the script and the files. bash takes its script from a
# pipe byte by byte, and the braces make it read the whole script before tar
# takes the rest of the input. Other shells read ahead and would lose files.
{
    cat << 'REMOTE'
{
set -e
umask 022
files=$(mktemp -d)
tar -xz -C "$files"

# The shell gets an account of its own. If a person already has that name, the
# shell would run as them and they could control it.
own_account() {
    account=$(getent passwd headland) || return 1
    IFS=: read -r _ _ number _ name home login <<< "$account"
    [ "$number" -lt 1000 ] && [ "$name" = "Headland shell" ] && [ "$home" = / ] &&
        [[ $login = */nologin ]] && [ "$(id -nG headland)" = headland ]
}
if getent passwd headland > /dev/null && ! own_account; then
    echo "This computer has another account named headland. Nothing was installed." >&2
    rm -r "$files"
    exit 1
fi

for package in libespeak-ng1 espeak-ng-data libasound2t64 kbd console-setup-linux; do
    # "dpkg -s" would also accept a package that was removed but left settings.
    if [ "$(dpkg-query -Wf '${db:Status-Status}' $package 2> /dev/null)" != installed ]; then
        apt-get update -q
        DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends $package
    fi
done < /dev/null
# The shell's own folders get these rights even if they were there before.
install -d -o root -g root -m 755 /usr/lib/headland /etc/headland
cp -r --remove-destination "$files/." /
rm -r "$files"
systemctl daemon-reload
systemd-sysusers headland.conf
own_account || { echo "The account for the shell is not as it should be." >&2; exit 1; }
sysctl -q -p /usr/lib/sysctl.d/90-headland.conf
# Nobody should lose the login on the first console to a shell that is silent.
give_up() {
    systemctl disable --now headland-shell.service
    systemctl unmask getty@tty1.service
    systemctl start getty@tty1.service
    echo "$1 It is installed but switched off, and the first console is a login." >&2
    exit 1
}
timeout 20 runuser -u headland -- /usr/lib/headland/headland-shell --check ||
    give_up "The shell cannot run on this computer."
systemctl mask --now getty@tty1.service
systemctl enable headland-shell.service
systemctl restart headland-shell.service || {
    systemctl --no-pager --lines=20 status headland-shell.service || true
    give_up "The shell did not start."
}
systemctl --no-pager --lines=5 status headland-shell.service
exit
}
REMOTE
    tar -cz --owner=0 --group=0 -C "$staging" .
} | "${ssh[@]}" "$HEADLAND_TARGET" sudo bash
