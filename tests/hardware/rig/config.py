"""Settings: the environment first, then local.conf (ignored by git), then these defaults."""
import os
from pathlib import Path

DEFAULTS = {
    "HEADLAND_RIG_HOST": "",                 # the computer the KVM is plugged into; empty: this one
    "HEADLAND_RIG_DIR": "/var/tmp/headland-rig",
    "HEADLAND_RIG_LOCK": "/var/tmp/headland-rig.lock",
    "HEADLAND_TARGET": "",                   # how the KVM's computer reaches the test laptop with ssh
    "HEADLAND_KVM_SERIAL": "/dev/ttyUSB0",
    "HEADLAND_KVM_VIDEO": "/dev/video0",
    "HEADLAND_KVM_AUDIO": "hw:0,0",
    "HEADLAND_SERVICE": "headland-shell.service",
    "HEADLAND_PROGRAM": "/usr/lib/headland/headland-shell",
    "HEADLAND_TRACE": "/run/headland/speech-trace.jsonl",
    "HEADLAND_SETTINGS": "/var/lib/headland/settings",  # what the person has chosen. The stand-in has none
    "HEADLAND_AUDIO_DEVICE": "default",      # where the stand-in plays; the real shell has its own
    # What the shell tells eSpeak NG. The reference speech is made with the same settings.
    "HEADLAND_VOICE": "en-us",
    "HEADLAND_RATE": "175",
    "HEADLAND_PITCH": "50",
}


def load(folder):
    settings = dict(DEFAULTS)
    path = Path(folder) / "local.conf"
    if path.exists():
        for line in path.read_text().splitlines():
            line = line.strip()
            if line and not line.startswith("#"):
                key, _, value = line.partition("=")
                settings[key.strip()] = value.strip()
    settings.update({k: v for k, v in os.environ.items() if k in DEFAULTS})
    return settings


def dump(settings):
    return "".join(f"{k}={v}\n" for k, v in settings.items())
