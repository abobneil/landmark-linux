"""The test laptop, reached with ssh: its service, its clock, its speech trace, its speech engine."""
import functools
import json
import shlex
import subprocess
import threading
import time

from . import RigError

# Prints CLOCK_MONOTONIC in nanoseconds for each line it reads, without starting a program each time.
CLOCK = r"""while read -r _; do
  { read -r _; read -r _; read -r _ _ now _; } < /proc/timer_list; echo "$now"
done"""

# Prints whether the built-in panel has power, how bright it is, and whether the memory that the
# screens show has anything in it, something in its upper quarter, where every picture begins, and a
# caption. Only the edge of a caption has that gray.
SCREEN = r"""import glob
read = lambda path: open(path).read().strip()
kinds = ("eDP", "LVDS", "DSI")
panels = [read(path) for path in glob.glob("/sys/class/drm/card*-*/enabled") if path.split("-")[1] in kinds]
light = [int(read(path)) for path in glob.glob("/sys/class/backlight/*/actual_brightness")]
memory = open("/dev/fb0", "rb").read()
print(len(panels), int("enabled" in panels), max(light, default=-1), int(any(memory)),
      int(any(memory[:len(memory) // 4])), int(bytes([144] * 3) in memory))
"""

# Prints whether anything can be seen, from before a key press until its words are over: "power" each
# time that changes and every tenth of a second, and "memory" after each look at all of it, always with
# the time. Each is a process of its own, because a look takes up to two tenths of a second.
WATCH = r"""import glob, mmap, os, time
def say(what, there):
    os.write(1, b"%s %f %d\n" % (what, time.monotonic(), there))
if os.fork():
    paths = [p for p in glob.glob("/sys/class/drm/card*-*/enabled") if p.split("-")[1] in ("eDP", "LVDS", "DSI")]
    files = [os.open(p, os.O_RDONLY) for p in paths + glob.glob("/sys/class/backlight/*/actual_brightness")]
    last, said = None, 0
    while True:
        there = any(os.pread(f, 20, 0).strip() not in (b"disabled", b"0") for f in files)
        if there != last or time.monotonic() - said > 0.1:
            say(b"power", there)
            last, said = there, time.monotonic()
        time.sleep(0.003)
screen = open("/dev/fb0", "rb")
memory = mmap.mmap(screen.fileno(), len(screen.read()), mmap.MAP_SHARED, mmap.PROT_READ)
while True:
    look = memory[:]
    say(b"memory", look.count(0) < len(look))
"""
GAP = 0.5  # seconds: what happens in a longer time between two looks could be missed

# What was so before the tests, until put_back() has made it so again. It is there as a whole or not at all.
BEFORE = "/var/lib/headland-rig"
FRONT = "/sys/class/tty/tty0/active"  # the console in front, such as "tty1"


class Target:
    def __init__(self, settings, folder):
        self.name = settings["HEADLAND_TARGET"]
        if not self.name:
            raise RigError("HEADLAND_TARGET is not set: see local.conf.example")
        self.service = settings["HEADLAND_SERVICE"]
        self.program = settings["HEADLAND_PROGRAM"]
        self.trace_path = settings["HEADLAND_TRACE"]
        self.settings_path = settings["HEADLAND_SETTINGS"]
        self.voice = [settings[f"HEADLAND_{x}"] for x in ("VOICE", "RATE", "PITCH")]
        self.ssh = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "ServerAliveInterval=2",
                    "-o", "ControlMaster=auto", "-o", f"ControlPath={folder}/ssh", "-o", "ControlPersist=20"]
        self.references = {}

    def run(self, command, data=b"", check=True, timeout=30):
        try:
            done = subprocess.run([*self.ssh, self.name, command], input=data, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            raise RigError(f"the laptop did not answer in {timeout} seconds")
        if check and done.returncode:
            raise RigError(f"on the laptop, {command.split()[0]} failed: {done.stderr.decode().strip()[-300:]}")
        return done.stdout

    def root(self, script, **options):
        return self.run("sudo bash -c " + shlex.quote(script), **options)

    @functools.cached_property
    def audio_device(self):
        """Where the shell sends its sound, unless the person chose something else."""
        found = self.root(f"systemctl start {self.service}; tr '\\0' '\\n' < /proc/$(systemctl show -P MainPID "
                          f"{self.service})/environ | sed -n 's/^HEADLAND_AUDIO_DEVICE=//p'").decode().strip()
        return found or "default"

    def screen_problem(self, wanted):
        """What is wrong if the screen should be `wanted`, or "". The pictures are not compared."""
        panels, power, light, anything, picture, caption = map(int, self.root("python3 -", data=SCREEN.encode()).split())
        return screen_problem(wanted, panels, power, light, anything, picture, caption)

    def version(self):
        """The checksum of the installed shell, so that no result mixes two versions of it."""
        return self.run(shlex.join(["sha256sum", "--", self.program])).decode().split()[0]

    def disconnect(self):
        subprocess.run([*self.ssh, "-O", "exit", self.name], capture_output=True)

    def note_before(self):
        """Remember what the tests change, unless a run that broke off has left its note."""
        path = shlex.quote(self.settings_path)
        self.root(f"""set -e
            [ ! -d {BEFORE} ] || exit 0
            rm -rf {BEFORE}.new; mkdir -m 700 {BEFORE}.new; cd {BEFORE}.new
            [ ! -e {path} ] || cp -p {path} settings
            cat {FRONT} > console
            if systemctl is-active -q {self.service}; then touch running; fi
            sync; mv {BEFORE}.new {BEFORE}""")

    def put_back(self):
        """Make everything as it was before the tests. Can be repeated, and can break off anywhere."""
        path = shlex.quote(self.settings_path)
        self.root(f"""set -e
            cd {BEFORE} 2>/dev/null || exit 0
            # It may not be installed, but it may not run on either.
            systemctl stop {self.service} || if systemctl is-active -q {self.service}; then exit 1; fi
            rm -f {self.trace_path} {self.trace_path}.old
            if [ -e settings ]; then cp -p settings {path}.new; mv {path}.new {path}; else rm -f {path}; fi
            chvt "$(tr -dc 0-9 < console)"
            [ ! -e running ] || systemctl start {self.service}
            sync; rm -rf {BEFORE}.old; mv {BEFORE} {BEFORE}.old; rm -rf {BEFORE}.old""")

    def prepare(self, chosen):
        """Before the next start: the shell's console in front, and these settings in the place of the
        person's own. See script.Test."""
        write = "true"
        if self.settings_path:
            path = shlex.quote(self.settings_path)
            # Otherwise Headland asks whether the person hears it.
            lines = {} if chosen is None else {"heard_device": chosen.get("sound_device") or self.audio_device, **chosen}
            text = "".join(f"{name}={value}\n" for name, value in lines.items())
            write = f"rm -f {path}" if chosen is None else (
                f"printf %s {shlex.quote(text)} > {path}; chown --reference=$(dirname {path}) {path}; chmod 600 {path}")
        self.root(f"""set -e
            systemctl stop {self.service}
            own=$(systemctl show -P TTYPath {self.service} | tr -dc 0-9)
            chvt "${{own:-1}}"
            {write}""")

    def restart_shell(self, wait=True):
        """Start the shell afresh with an empty trace. Returns the moment it was told to start.

        With `wait` it returns only when the shell says that it is ready.
        """
        self.root(f"systemctl stop {self.service}; rm -f {self.trace_path} {self.trace_path}.old; systemctl reset-failed {self.service} "
                  "2>/dev/null; true")
        told = time.monotonic()
        self.root(f"systemctl start {'' if wait else '--no-block '}{self.service}")
        return told

    def reboot(self, timeout=150):
        """Restart the laptop and wait until ssh answers again."""
        if self.run(f"systemctl is-enabled {self.service} || true").strip() != b"enabled":
            raise RigError(f"{self.service} is not set to start with the laptop, so restarting it proves nothing")
        old = self.run("cat /proc/sys/kernel/random/boot_id")
        self.root("systemctl reboot", check=False)
        self.disconnect()
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            time.sleep(1)
            try:
                new = self.run("cat /proc/sys/kernel/random/boot_id", check=False, timeout=8)
            except RigError:
                new = b""
            if new and new != old:
                return
            self.disconnect()
        raise RigError(f"the laptop did not come back within {timeout} seconds of restarting")

    def reference(self, text, rate=None, pitch=None):
        """The same words from the laptop's own eSpeak NG, as (samples per second, 16-bit mono data)."""
        voice, usual_rate, usual_pitch = self.voice
        rate, pitch = int(rate or usual_rate), int(usual_pitch if pitch is None else pitch)
        key = (text, rate, pitch)
        if key not in self.references:
            if rate >= 450:  # as the shell does, see espeak.rs
                rate += rate // 7
            out = self.run(shlex.join(["espeak-ng", "-v", voice, "-s", str(rate), "-p", str(pitch), "--stdout", "--", text]))
            if out[:4] != b"RIFF":
                raise RigError("eSpeak NG on the laptop gave no sound")
            self.references[key] = (int.from_bytes(out[24:28], "little"), out[44:len(out) // 2 * 2])
        return self.references[key]


def screen_problem(wanted, panels, power, light, anything, picture, caption):
    if not panels or light < 0:
        raise RigError("the laptop has no built-in panel whose power and light could be checked")
    if wanted == "the screen off":
        found = [what for what, there in (("the panel has power", power), ("the panel is lit", light),
                                          ("the picture is still there to be read", anything)) if there]
        return " and ".join(found)
    # A caption that nobody can see is none, and that there is none shows only on a screen that is on.
    if not (power and light and picture):
        return "the screen is off or black"
    if "caption" in wanted and caption != (wanted == "a caption"):
        return f"{wanted} was expected on the screen"
    return ""


class Watch:
    """Watches the screen of the laptop, to tell whether it was off before the shell said so."""

    def __init__(self, target):
        self.seen = []  # ("power" or "memory", time there, whether there was something to see)
        self.process = subprocess.Popen([*target.ssh, target.name, f"sudo timeout 60 python3 -c {shlex.quote(WATCH)}"],
                                        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
        self.thread = threading.Thread(target=self._read, daemon=True)
        self.thread.start()
        deadline = time.monotonic() + 10
        while {what for what, _, _ in list(self.seen)} != {"power", "memory"}:
            if time.monotonic() > deadline or not self.thread.is_alive():
                self.stop()
                raise RigError("cannot watch the laptop's screen")
            time.sleep(0.01)

    def _read(self):
        for line in self.process.stdout:
            what, moment, there = line.split()
            self.seen.append((what.decode(), float(moment), there == b"1"))

    def problem(self, said, over):
        """What could still be seen at the time `said` on the laptop's clock, or later. Or "". The words
        were over at the time `over`, and until then nothing may have been missed."""
        for what, name in (("power", "the panel was on"), ("memory", "the picture was there to be read")):
            seen = [(moment, there) for kind, moment, there in self.seen if kind == what]
            if seen[-1][0] < over or any(b - a > GAP for (a, _), (b, _) in zip(seen, seen[1:])):
                raise RigError("the laptop's screen was not watched all the time")
            dark_since = None
            for moment, there in seen:
                dark_since = None if there else moment if dark_since is None else dark_since
            if dark_since is None:
                return f"{name} all the time"
            if dark_since > said:
                return f"{name} up to {(dark_since - said) * 1000:.0f} ms after the last words began"
        return ""

    def stop(self):
        self.process.terminate()
        self.process.wait(timeout=10)
        self.thread.join(timeout=3)


class Clock:
    """Turns times on the laptop's clock into times on this computer's, all through a test.

    One measurement is not enough: after a start, time synchronisation drags even the laptop's
    monotonic clock along by several milliseconds a second. The laptop reads its clock somewhere
    between our question and its answer, so the fastest of several round trips tells the most.
    """

    def __init__(self, target):
        self.samples = []  # (time there, time here minus time there, uncertainty)
        self.stopping = threading.Event()
        self.process = subprocess.Popen([*target.ssh, target.name, "sudo bash -c " + shlex.quote(CLOCK)],
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.thread = threading.Thread(target=self._measure, daemon=True)
        self.thread.start()
        deadline = time.monotonic() + 10
        while not self.samples:
            if time.monotonic() > deadline or not self.thread.is_alive():
                self.stop()
                raise RigError("cannot read the laptop's clock")
            time.sleep(0.01)

    def _measure(self):
        try:
            while not self.stopping.is_set():
                trips = []
                for _ in range(8):
                    asked = time.monotonic()
                    self.process.stdin.write(b"\n")
                    self.process.stdin.flush()
                    there = int(self.process.stdout.readline()) / 1e9
                    answered = time.monotonic()
                    trips.append((answered - asked, there, (asked + answered) / 2 - there))
                trip, there, offset = min(trips)
                self.samples.append((there, offset, trip / 2))
                self.stopping.wait(0.3)
        except (ValueError, OSError):
            pass  # the connection broke; check() notices

    def here(self, there):
        samples = self.samples
        if there <= samples[0][0]:
            return there + samples[0][1]
        for (t1, o1, _), (t2, o2, _) in zip(samples, samples[1:]):
            if there <= t2:
                return there + o1 + (o2 - o1) * (there - t1) / (t2 - t1)
        return there + samples[-1][1]

    def check(self):
        """Raises RigError unless the clock was measured well, and up to now."""
        there, offset, _ = self.samples[-1]
        if time.monotonic() - (there + offset) > 5:
            raise RigError("lost the connection that reads the laptop's clock")
        worst = max(doubt for _, _, doubt in self.samples)
        if worst > 0.03:
            raise RigError(f"the laptop's clock is only known to {worst * 1000:.0f} ms: the network is too slow")

    def stop(self):
        self.stopping.set()
        self.thread.join(timeout=3)
        self.process.terminate()
        self.process.wait(timeout=10)


def read_trace(raw):
    """(events, broken lines). A crash may leave a broken line behind."""
    events, broken = [], []
    for line in raw.splitlines():
        try:
            event = json.loads(line)
            event["seq"], event["t_ms"], event["event"]
            events.append(event)
        except (ValueError, KeyError, TypeError):
            broken.append(line.decode(errors="replace"))
    return events, broken


class Trace:
    """The shell's speech trace. Times stay on the laptop's clock.

    While a test runs it is followed line by line, to press the next key at the right moment. The
    judgement uses finish(), which reads it again as a whole: the shell sets a full trace aside
    under another name, and a follower could miss the last lines of it.
    """

    def __init__(self, target):
        self.target, self.events, self.raw, self.broken = target, [], b"", []
        self.process = subprocess.Popen(
            [*target.ssh, target.name, f"sudo tail -n +1 -F {shlex.quote(target.trace_path)} 2>/dev/null"],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
        self.thread = threading.Thread(target=self._read, daemon=True)
        self.thread.start()

    def _read(self):
        for line in self.process.stdout:
            self.raw += line
            self.events += read_trace(line)[0]

    def finish(self):
        path = self.target.trace_path
        self.raw = self.target.root(f"cat {path}.old {path} 2>/dev/null; true")
        self.events, self.broken = read_trace(self.raw)
        numbers = [event["seq"] for event in self.events]
        missing = sum(b - a - 1 for a, b in zip(numbers, numbers[1:]))
        if numbers != sorted(set(numbers)) or missing > len(self.broken):
            raise RigError("lines are missing from the speech trace, or are out of order")

    def stop(self):
        self.process.terminate()
        self.process.wait(timeout=10)
        self.thread.join(timeout=3)
