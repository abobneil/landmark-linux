"""The part that runs on the computer the KVM is plugged into. Start it with ../run."""
import argparse
import fcntl
import json
import re
import shutil
import signal
import statistics
import sys
import tempfile
import time
import traceback
import wave
from pathlib import Path

from . import RigError, capture, config, script, sound, standin
from .keyboard import Keyboard
from .runner import Runner
from .target import Target

HERE = Path(__file__).resolve().parent.parent


def take_lock(path, wait=900):
    handle = open(path, "a")
    deadline = time.monotonic() + wait
    waiting = False
    while True:
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return handle
        except BlockingIOError:
            if not waiting:
                print("Waiting: someone else is using the laptop.", flush=True)
                waiting = True
            if time.monotonic() > deadline:
                raise RigError(f"the laptop was still in use after {wait // 60} minutes")
            time.sleep(1)


def spread(values):
    return f"median {statistics.median(values) * 1000:.0f} ms, worst {max(values) * 1000:.0f} ms"


class Report:
    def __init__(self, folder, keep_all):
        self.folder, self.keep_all = folder, keep_all
        self.results, self.lines, self.version = [], [], ""

    def say(self, line=""):
        print(line, flush=True)
        self.lines.append(line)

    def run(self, runner, test, label, failed="FAIL"):
        """Run one test and print its result. A failed test keeps its evidence."""
        folder = self.folder / re.sub(r"\W+", "-", label).strip("-").lower()
        folder.mkdir(parents=True)
        result = runner.run(test, lambda name: folder / name)
        if runner.target.version() != self.version:
            raise RigError("the shell on the laptop was replaced during the run, so its results mix two versions")
        self.results.append(result)
        self.say(f"{failed if result.failures else 'PASS'}  {label}")
        for failure in result.failures:
            self.say(f"      {failure}")
        for note in result.notes:
            self.say(f"      note: {note}")
        if result.failures or self.keep_all:
            self.say(f"      evidence: {folder.name}/")
        else:
            shutil.rmtree(folder)
        return result

    def keep_references(self, target):
        folder = self.folder / "references"
        folder.mkdir(exist_ok=True)
        for number, ((text, speed, pitch), (rate, data)) in enumerate(target.references.items() if target else ()):
            with wave.open(str(folder / f"{number}.wav"), "wb") as out:
                out.setparams((1, 2, rate, 0, "NONE", ""))
                out.writeframes(data)
            (folder / f"{number}.txt").write_text(f"{speed} words a minute, pitch {pitch}\n{text}\n")

    def finish(self, target=None, bench=None):
        def every(name):
            return [value for result in self.results for value in getattr(result, name)]

        delays, lags, silences, speeds = every("delays"), every("lags"), every("silences"), every("speeds")
        if delays:
            self.say(f"Key press to sound: {spread(delays)}, {len(delays)} presses.")
            self.say(f"  Of that, from the KVM to the key in the trace: {spread(every('key_delays'))}.")
            self.say(f"  Of that, from the key to 'started' in the trace: {spread(every('trace_delays'))}.")
        if lags:
            self.say(f"'started' in the trace to sound at the KVM: {spread(lags)}.")
        if bench and lags:
            waiting = statistics.median(lags) - bench.recording
            self.say(f"  Of that, {bench.recording * 1000:.0f} ms is the recording, so the sound leaves the laptop "
                     f"{waiting * 1000:.0f} ms after 'started'.")
        if boots := every("boot_to_speech"):
            self.say(f"Kernel start to the first spoken word: median {statistics.median(boots):.2f} s, "
                     f"worst {max(boots):.2f} s, {len(boots)} measured.")
        if silences:
            self.say(f"Key press to silence, when speech is stopped: {spread(silences)}.")
        if differences := every("differences"):
            self.say(f"Difference from the reference speech: at most {max(differences):.1f} dB, "
                     f"the limit is {sound.PIECE_LIMIT} dB.")
        if speeds:
            speed = max(speeds, key=abs)
            self.say(f"Playing speed: at most {abs(speed) * 100:.1f}% too {'slow' if speed > 0 else 'fast'}.")
        if self.keep_all:
            self.keep_references(target)
        (self.folder / "summary.txt").write_text("\n".join(self.lines) + "\n")
        (self.folder / "results.json").write_text(json.dumps([vars(r) for r in self.results], indent=1))


def read_tests(paths):
    return [script.parse(Path(p).read_text(), Path(p).name) for p in paths]


def main():
    parser = argparse.ArgumentParser(prog="run")
    parser.add_argument("tests", nargs="*")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--prove", action="store_true")
    parser.add_argument("--remove-stand-in", action="store_true")
    parser.add_argument("--results", default="results")
    options = parser.parse_args()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(2))
    signal.signal(signal.SIGHUP, lambda *_: sys.exit(2))

    settings = config.load(HERE)
    results = Path(options.results)
    results.mkdir(parents=True, exist_ok=True)
    report = Report(results, options.keep)
    lock = keyboard = target = runner = None
    installed = False
    sockets = tempfile.mkdtemp(prefix="rig-")
    ok = False
    code = 2
    try:
        tests = [] if options.remove_stand_in else read_tests(options.tests or sorted((HERE / "tests").glob("*.test")))
        lock = take_lock(Path(settings["HEADLAND_RIG_LOCK"]).expanduser())
        real = settings["HEADLAND_SERVICE"]
        if options.prove or options.remove_stand_in:
            settings.update(standin.SETTINGS)
        target = Target(settings, sockets)
        if options.remove_stand_in:
            standin.remove(target)
            target.root(f"if systemctl is-enabled -q {real}; then systemctl start {real}; fi")
            print("The stand-in is gone from the laptop, and the real shell runs if it is installed.")
            return 0
        if options.prove:
            installed = True
            standin.install(target, HERE / "standin", settings["HEADLAND_AUDIO_DEVICE"], real)
        report.version = target.version()
        report.say(f"Testing the program with the checksum {report.version}.")
        keyboard = Keyboard(settings["HEADLAND_KVM_SERIAL"])
        runner = Runner(target, keyboard, settings)
        for number in range(1, options.repeat + 1):
            suffix = f" (run {number})" if options.repeat > 1 else ""
            if options.prove:
                ok = standin.prove(runner, report, HERE, suffix) and (ok or number == 1)
            else:
                for test in tests:
                    report.run(runner, test, test.name + suffix)
                ok = not any(r.failures for r in report.results)
                # Nothing checks the picture. It is there for somebody to look at.
                if not capture.screenshot(settings["HEADLAND_KVM_VIDEO"], results / f"screen-{number}.png"):
                    report.say("note: no screenshot, the KVM's video is busy or missing")
        passed = sum(not r.failures for r in report.results)
        if options.prove:
            report.say("The rig caught every mistake." if ok else "THE RIG MISSED SOMETHING: see above.")
        else:
            report.say(f"{passed} of {len(report.results)} passed.")
        report.finish(target, runner.bench)
        code = 0 if ok else 1
    except (RigError, script.ScriptError, OSError) as error:
        # Not a failed test: nothing was learned about Headland.
        report.say(f"RIG PROBLEM: {error}")
        report.finish()
    finally:
        # Whatever happened, the real shell runs again at the end, and at its beginning.
        for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
            signal.signal(number, lambda *_: None)  # a second Ctrl+C must not break this off
        for last_try in (False, True):
            try:
                if installed:
                    standin.remove(target)
                elif runner:
                    target.restore_settings()
                    target.restart_shell()
                break
            except RigError as error:
                target.disconnect()  # the next try connects anew
                if last_try:
                    print(f"RIG PROBLEM: the laptop is not as it was. Use --remove-stand-in. {error}")
                    code = 2
        if keyboard:
            keyboard.close()
        if target:
            target.disconnect()
        shutil.rmtree(sockets, ignore_errors=True)
        if lock:
            lock.close()
    return code


try:
    sys.exit(main())
except Exception:  # a fault of the rig, and never a failed test
    traceback.print_exc()
    sys.exit(2)
