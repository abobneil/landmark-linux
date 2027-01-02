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
# These are written to /etc/headland/shell.env on the computer, if set:
#   HEADLAND_AUDIO_DEVICE  "default", or "plughw:" with the number or name of a
#                          sound card and the number of a device: plughw:0,3
#   HEADLAND_SPEECH_TRACE  record everything spoken and typed in this file
#   HEADLAND_SHUT_DOWN     "reboot" on a test machine that nobody can turn on
#   HEADLAND_CAPTIONS      "always" shows the words being spoken from the start
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -f local.env ]; then
    set -a; . ./local.env; set +a
fi
: "${HEADLAND_TARGET:?set HEADLAND_TARGET to user@computer}"
read -ra ssh <<< "${HEADLAND_SSH:-ssh}"

if [ "${1:-}" = --remove ]; then
    "${ssh[@]}" "$HEADLAND_TARGET" sudo sh << 'REMOTE'
systemctl disable --now headland-shell.service
rm -rf /usr/lib/headland /usr/share/doc/headland /etc/headland /run/headland /var/lib/headland
rm -f /usr/lib/systemd/system/headland-shell.service /usr/lib/sysusers.d/headland.conf \
    /usr/lib/sysctl.d/90-headland.conf /usr/lib/systemd/system.conf.d/90-headland.conf
systemctl unmask getty@tty1.service
systemctl daemon-reload
systemctl start getty@tty1.service
REMOTE
    exit
fi

# Cargo has several settings for where it builds. This one goes before all, and
# without the old program nothing but the new one can be installed.
target=${CARGO_TARGET_DIR:-$PWD/target}
program=$target/release/headland-shell
rm -f "$program"
tools/debian-13.sh cargo build --release --locked --target-dir "$target"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
cp -r system/. "$staging"
install "$program" "$staging/usr/lib/headland/"
# The letters of the picture are in the program, and their license asks for this.
install -D crates/shell/font/OFL.TXT "$staging/usr/share/doc/headland/letters-license.txt"
mkdir -p "$staging/etc/headland"
for name in HEADLAND_AUDIO_DEVICE HEADLAND_SPEECH_TRACE HEADLAND_SHUT_DOWN HEADLAND_CAPTIONS; do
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

# The shell's own folders get these rights even if they were there before.
install -d -o root -g root -m 755 /usr/lib/headland /etc/headland
cp -r --remove-destination "$files/." /
rm -r "$files"
systemctl daemon-reload
systemd-sysusers headland.conf
own_account || { echo "The account for the shell is not as it should be." >&2; exit 1; }
install -d -o headland -g headland -m 700 /var/lib/headland
sysctl -q -p /usr/lib/sysctl.d/90-headland.conf
# Nobody should lose the login on the first console to a shell that is silent.
give_up() {
    systemctl disable --now headland-shell.service
    systemctl unmask getty@tty1.service
    systemctl start getty@tty1.service
    echo "$1 It is installed but switched off, and the first console is a login." >&2
    exit 1
}
# The sound card may come later, but not with a wrong name.
device=$(grep ^HEADLAND_AUDIO_DEVICE= /etc/headland/shell.env || true)
timeout 20 runuser -u headland -- \
    env ${device:+"$device"} /usr/lib/headland/headland-shell --check-device ||
    give_up "The shell does not know this sound device."
# That may be right, such as for a USB headset, so it is only said.
card=$(sed -n 's/^HEADLAND_AUDIO_DEVICE=plughw:\([^,]*\),.*/\1/p' /etc/headland/shell.env)
if [ ! -e "/proc/asound/${card:-0}" ] && [ ! -e "/proc/asound/card${card:-0}" ]; then
    echo "The sound card ${card:-0} is not there at the moment. The shell waits for it in silence." >&2
fi
# This starts everything but the console and the sound card.
timeout 20 runuser -u headland -- \
    env HEADLAND_AUDIO_DEVICE=null /usr/lib/headland/headland-shell --check ||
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
