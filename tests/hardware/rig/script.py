"""Reads the test files. The README explains the language to the people who write them."""
import re
from dataclasses import dataclass, field

from . import keyboard


class ScriptError(Exception):
    pass


@dataclass
class Step:
    line: int
    kind: str            # restart shell, restart computer, press, type, expect, rest, sound, silence, rate, pitch, key to sound, screen
    text: str = ""
    limit: float | None = None
    interrupted: bool = False
    paused: bool = False     # the next key holds these words, and a later one lets them go on
    failed: bool = False
    unspoken: bool = False
    unheard: bool = False    # it goes to a sound device that the rig does not hear
    key_limit: bool = False  # the limit is the one for key to sound
    elsewhere: bool = False  # the key goes to another text console, not to the shell


@dataclass
class Test:
    name: str
    steps: list
    # What the person has chosen before the test, as in Headland's file. None: nothing, as after the installation.
    settings: dict | None = field(default_factory=dict)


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
    (r"press (.+) at the text console", lambda m: ("press", {"text": m[1], "elsewhere": True})),
    (r"press (.+)", lambda m: ("press", {"text": m[1]})),
    (rf"type {QUOTED}", lambda m: ("type", {"text": m[1]})),
    (r"expect key to sound within the limit", lambda m: ("key to sound", {})),
    (rf"expect interrupted sound{WITHIN}",
     lambda m: ("sound", {"limit": seconds(m[1], m[2]), "interrupted": True})),
    (rf"expect unspoken {QUOTED}", lambda m: ("expect", {"text": m[1], "unspoken": True})),
    (rf"expect {QUOTED} within the key to sound limit", lambda m: ("expect", {"text": m[1], "key_limit": True})),
    (r"expect a sound within the key to sound limit", lambda m: ("sound", {"key_limit": True})),
    (rf"expect a sound{WITHIN}", lambda m: ("sound", {"limit": seconds(m[1], m[2])})),
    (r"expect (the screen on|the screen off|a caption|no caption)", lambda m: ("screen", {"text": m[1]})),
    (rf"expect silence for {TIME}", lambda m: ("silence", {"limit": seconds(m[1], m[2])})),
    (rf"expect interrupted {QUOTED}{WITHIN}",
     lambda m: ("expect", {"text": m[1], "limit": seconds(m[2], m[3]), "interrupted": True})),
    (rf"expect unheard {QUOTED}{WITHIN}",
     lambda m: ("expect", {"text": m[1], "limit": seconds(m[2], m[3]), "unheard": True})),
    (rf"expect paused {QUOTED}", lambda m: ("expect", {"text": m[1], "paused": True})),
    (r"expect the rest", lambda m: ("rest", {})),
    (rf"expect failure of {QUOTED}", lambda m: ("expect", {"text": m[1], "failed": True})),
    (rf"expect {QUOTED}{WITHIN}", lambda m: ("expect", {"text": m[1], "limit": seconds(m[2], m[3])})),
    (r"speech is now (\d+) words a minute", lambda m: ("rate", {"text": m[1]})),
    (r"pitch is now (\d+) percent", lambda m: ("pitch", {"text": m[1]})),
]
ACTIONS = {"restart shell", "restart computer", "press", "type"}


def misplaced(step, steps):
    """Why `step` cannot follow `steps`, or "". A line that would not be checked is never accepted."""
    before = steps[-1] if steps else None
    acting = step.kind in ACTIONS
    if step.kind.startswith("restart") != (not steps):
        return "a test starts with 'restart Headland' or 'restart the computer', and has only one of them"
    if not before:
        return ""
    if before.kind == "key to sound":
        return "'expect key to sound within the limit' has to be the last step"
    if before.interrupted and not acting:
        return "after 'expect interrupted' comes the key press that interrupts"
    if before.paused and not acting:
        return "after 'expect paused' comes the key press that holds the words"
    held = sum(s.paused for s in steps) > sum(s.kind == "rest" for s in steps)
    if step.kind == "rest" and not (held and before.kind == "press"):
        return "'expect the rest' comes after the key press that lets paused words go on"
    if before.unspoken and not (step.kind == "sound" and step.interrupted):
        return "after 'expect unspoken' comes 'expect interrupted sound'"
    action = max(number for number, s in enumerate(steps) if s.kind in ACTIONS)
    words = [s for s in steps[action:] if s.kind == "expect" and not s.failed]
    if step.text == "the screen off" and (not words or steps[action].kind == "restart computer"):
        return "'expect the screen off' comes after words, and not right after the computer starts"
    if before.kind == "screen" and not acting and step.kind != "screen":
        return "after the last words comes what the screen shows, and then the next key press"
    if before.kind == "silence" and not acting and step.kind not in ("key to sound", "screen"):
        return "after 'expect silence' comes the next key press"
    if step.unspoken and not before.kind.startswith("restart"):
        return "'expect unspoken' comes right after the restart"
    if step.kind == "sound" and not (before.kind.startswith("restart") or before.kind == "press" or before.unspoken):
        return "a sound can be expected only right after the restart or a key press"
    if step.key_limit and before.kind != "press":
        return "the key to sound limit is for the first sound after a key press"
    return ""


def parse(source, path=""):
    name, steps, settings = None, [], {}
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
        if line.startswith("Settings:"):
            if steps:
                raise ScriptError(f"{where}: the settings come before the first step")
            pairs = [pair.strip().partition("=") for pair in re.split(r",\s", line[9:])]
            if line[9:].strip() == "none":
                settings = None
            elif all(separator and value for _, separator, value in pairs):
                settings = {name: value for name, _, value in pairs}
            else:
                raise ScriptError(f"{where}: settings look like 'rate=300, volume=20', or 'none'")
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
        if problem := misplaced(step, steps):
            raise ScriptError(f"{where}: {problem}")
        steps.append(step)
    if not name or not steps:
        raise ScriptError(f"{path}: a test needs a 'Test:' line and steps")
    if steps[-1].interrupted or steps[-1].unspoken:
        raise ScriptError(f"{path} line {steps[-1].line}: the key press that interrupts is missing")
    if sum(s.paused for s in steps) != sum(s.kind == "rest" for s in steps):
        raise ScriptError(f"{path}: 'expect paused' needs an 'expect the rest' later")
    return Test(name, steps, settings)
