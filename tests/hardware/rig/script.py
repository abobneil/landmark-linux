"""Reads the test files. The README explains the language to the people who write them."""
import re
from dataclasses import dataclass

from . import keyboard


class ScriptError(Exception):
    pass


@dataclass
class Step:
    line: int
    kind: str            # restart shell, restart computer, press, type, expect, sound, silence, rate, key to sound
    text: str = ""
    limit: float | None = None
    interrupted: bool = False
    failed: bool = False
    unspoken: bool = False
    key_limit: bool = False  # the limit is the one for key to sound


@dataclass
class Test:
    name: str
    steps: list


TIME = r"(\d+(?:\.\d+)?) (milliseconds?|ms|seconds?|s)"
WITHIN = rf"(?: within {TIME})?"
QUOTED = r'"([^"]+)"'


def seconds(number, unit):
    if number is None:
        return None
    return float(number) / (1000 if unit.startswith("m") else 1)


PATTERNS = [
    (r"restart Headland", lambda m: ("restart shell", {})),
    (r"restart the computer", lambda m: ("restart computer", {})),
    (r"press (.+)", lambda m: ("press", {"text": m[1]})),
    (rf"type {QUOTED}", lambda m: ("type", {"text": m[1]})),
    (r"expect key to sound within the limit", lambda m: ("key to sound", {})),
    (rf"expect interrupted sound{WITHIN}",
     lambda m: ("sound", {"limit": seconds(m[1], m[2]), "interrupted": True})),
    (rf"expect unspoken {QUOTED}", lambda m: ("expect", {"text": m[1], "unspoken": True})),
    (rf"expect {QUOTED} within the key to sound limit", lambda m: ("expect", {"text": m[1], "key_limit": True})),
    (rf"expect a sound{WITHIN}", lambda m: ("sound", {"limit": seconds(m[1], m[2])})),
    (rf"expect silence for {TIME}", lambda m: ("silence", {"limit": seconds(m[1], m[2])})),
    (rf"expect interrupted {QUOTED}{WITHIN}",
     lambda m: ("expect", {"text": m[1], "limit": seconds(m[2], m[3]), "interrupted": True})),
    (rf"expect failure of {QUOTED}", lambda m: ("expect", {"text": m[1], "failed": True})),
    (rf"expect {QUOTED}{WITHIN}", lambda m: ("expect", {"text": m[1], "limit": seconds(m[2], m[3])})),
    (r"speech is now (\d+) words a minute", lambda m: ("rate", {"text": m[1]})),
]
ACTIONS = {"restart shell", "restart computer", "press", "type"}


def steps_since_action(steps):
    last = max((i for i, s in enumerate(steps) if s.kind in ACTIONS), default=0)
    return steps[last + 1:]


def parse(source, path=""):
    name, steps = None, []
    for number, line in enumerate(source.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        where = f"{path} line {number}"
        if line.startswith("Test:"):
            if name:
                raise ScriptError(f"{where}: a file holds one test")
            name = line[5:].strip()
            continue
        for pattern, build in PATTERNS:
            if match := re.fullmatch(pattern, line):
                kind, fields = build(match)
                break
        else:
            raise ScriptError(f"{where}: cannot understand {line!r}")
        step = Step(number, kind, **fields)
        try:
            if kind == "press":
                keyboard.parse_combination(step.text)
        except ValueError as error:
            raise ScriptError(f"{where}: {error}")
        if kind == "type" and not all(c in keyboard.CHARACTERS for c in step.text):
            raise ScriptError(f"{where}: the KVM's US keyboard cannot type that")
        if not steps and kind not in ("restart shell", "restart computer"):
            raise ScriptError(f"{where}: a test starts with 'restart Headland' or 'restart the computer'")
        if steps and kind == "restart computer":
            raise ScriptError(f"{where}: 'restart the computer' can only be the first step")
        if steps and steps[-1].kind == "key to sound":
            raise ScriptError(f"{where}: 'expect key to sound within the limit' has to be the last step")
        if kind not in ACTIONS and any(s.interrupted for s in steps_since_action(steps)):
            raise ScriptError(f"{where}: after 'expect interrupted' comes the key press that interrupts")
        steps.append(step)
    if not name or not steps:
        raise ScriptError(f"{path}: a test needs a 'Test:' line and steps")
    if steps[-1].interrupted:
        raise ScriptError(f"{path} line {steps[-1].line}: after 'expect interrupted' comes the key press that interrupts")
    return Test(name, steps)
