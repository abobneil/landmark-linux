"""The delay that the test bench itself adds to "key press to sound".

Two parts, both measured without the shell: from sending a key to the laptop's kernel having it,
and from the laptop's sound card playing a sample to this computer recording it. An error in
lining up the two clocks makes one part longer and the other shorter by as much, so it cancels
out of their sum.
"""
import json
import shlex
import statistics
import subprocess
import threading
import time
from array import array
from dataclasses import dataclass
from pathlib import Path

from . import RigError, capture
from .target import Clock


@dataclass
class BenchDelay:
    key: float = 0.0       # seconds, medians
    recording: float = 0.0
    doubt: float = 0.0     # how far a single press can be off
    clicks: int = 0
    keys: int = 0

    @property
    def total(self):
        return self.key + self.recording


def spread(values):
    """Half the distance between the 5th and the 95th percentile."""
    return (percentile(values, 95) - percentile(values, 5)) / 2


def percentile(values, percent):
    ordered = sorted(values)
    return ordered[max(0, -(-len(ordered) * percent // 100) - 1)]


def measure(target, keyboard, settings):
    device = target.audio_device()
    target.root(f"systemctl stop {target.service}")  # the probe needs the sound device
    recorder = clock = process = None
    events, sent = [], []
    try:
        recorder = capture.Recorder(settings["HEADLAND_KVM_AUDIO"])
        clock = Clock(target)
        code = (Path(__file__).parent / "delay_probe.py").read_text()
        process = subprocess.Popen([*target.ssh, target.name, f"sudo python3 -u -c {shlex.quote(code)} {shlex.quote(device)}"],
                                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        reader = threading.Thread(target=lambda: events.extend(json.loads(line) for line in process.stdout), daemon=True)
        reader.start()
        deadline = time.monotonic() + 10
        while not events:
            if time.monotonic() > deadline or process.poll() is not None:
                raise RigError("the delay probe did not start on the laptop; it needs python3 there")
            time.sleep(0.01)
        while process.poll() is None and len(sent) < 40:
            sent.append(keyboard.press("right shift")[1])
            time.sleep(0.0837)  # out of step with the clicks and with the USB polling
        process.wait(timeout=20)
        reader.join(timeout=2)
        clock.check()
        if process.returncode:
            raise RigError(f"the delay probe failed: {process.stderr.read().decode().strip()[-200:]}")
    finally:
        try:
            recording = recorder.stop() if recorder else None
            if clock:
                clock.stop()
        finally:
            stop = ""
            if process and process.poll() is None:  # broken off: the probe still holds the sound device
                process.kill()
                stop = f"kill {events[0]['ready']}; " if events else ""
            target.root(f"{stop}systemctl start {target.service}")
    return evaluate(events, sent, recording, clock)


def evaluate(events, sent, recording, clock):
    samples = array("h", recording.data)[::2]
    sounds = []
    for event in events:
        if "click" not in event:
            continue
        played = clock.here(event["click"])
        first = recording.sample_at(played - 0.02)
        heard = next((i for i in range(first, min(first + capture.RATE // 8, len(samples))) if abs(samples[i]) > 4000), None)
        if heard is not None:
            sounds.append(recording.time_of(heard) - played)
    received = [clock.here(event["key"]) for event in events if "key" in event]
    keys = []
    for moment in sent:
        after = [r - moment for r in received if -0.005 < r - moment < 0.05]
        if after:
            keys.append(min(after, key=abs))
    if len(sounds) < 20 or len(keys) < 20:
        raise RigError(f"the delay probe got only {len(sounds)} clicks and {len(keys)} keys through")
    return BenchDelay(statistics.median(keys), statistics.median(sounds), spread(keys) + spread(sounds), len(sounds), len(keys))
