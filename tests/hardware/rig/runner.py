"""Runs one test: presses the keys, follows the trace, records the sound, then judges all of it."""
import array
import difflib
import time
from dataclasses import dataclass, field

from . import RigError, capture, sound
from .keyboard import traced_name
from .script import ACTIONS
from .target import Clock, Trace

LIMIT = 0.5          # seconds from a key press (or the end of the last speech) to the next sound
RESTART_LIMIT = 5.0
GRACE = 2.0          # how much longer to wait, so that "too slow" can be told from "missing"
SETTLE = 0.4         # quiet time after the last expected speech, in which an extra one shows up
BEFORE, AFTER = 0.05, 0.7   # the sound begins this much around the moment the trace says it started
STOPS = 0.25         # interrupted speech has to be silent this long after the trace says so
SHORT = 0.25         # interrupted speech shorter than this cannot be compared with anything


@dataclass
class Utterance:
    id: int
    text: str
    times: dict = field(default_factory=dict)  # event -> time on this computer's clock
    doubled: bool = False
    line: int = 0


@dataclass
class Group:
    """One action and everything that is expected before the next action."""
    action: object
    expected: list = field(default_factory=list)
    began: float = 0.0  # when its first key was sent, and its last one: Insert, then Tab
    at: float = 0.0
    utterances: list = field(default_factory=list)
    keys: list = field(default_factory=list)


@dataclass
class Result:
    name: str
    failures: list = field(default_factory=list)
    delays: list = field(default_factory=list)        # key press to sound, seconds, heard at the KVM
    trace_delays: list = field(default_factory=list)  # key in the shell to "started", seconds
    lags: list = field(default_factory=list)          # "started" in the trace to sound at the KVM, seconds
    likeness: list = field(default_factory=list)      # correlation of the sound with the reference
    speeds: list = field(default_factory=list)        # how much slower than the reference it played
    notes: list = field(default_factory=list)
    utterances: int = 0


def group_steps(steps):
    groups = []
    for step in steps:
        if step.kind in ACTIONS:
            groups.append(Group(step))
        else:
            groups[-1].expected.append(step)
    return groups


def collect(events, clock):
    """Trace events -> utterances in the order they were queued, and key events."""
    utterances, keys = {}, []
    for event in events:
        moment = clock.here(event["t_ms"] / 1000)
        if event["event"] == "key":
            keys.append((moment, event.get("key")))
            continue
        item = utterances.setdefault(event.get("id"), Utterance(event.get("id"), event.get("text")))
        item.doubled |= event["event"] in item.times or event.get("text") != item.text
        item.times[event["event"]] = moment
    return list(utterances.values()), keys


def quote(items):
    return ", ".join(f'"{x}"' for x in items)


def word_problems(group):
    """The exact words, in order: nothing missing, nothing extra, nothing cut off by surprise."""
    wanted = [s for s in group.expected if s.kind == "expect"]
    got = group.utterances
    texts = [u.text for u in got]
    line = wanted[0].line if wanted else group.action.line
    problems = []
    for what, a, b, c, d in difflib.SequenceMatcher(None, [s.text for s in wanted], texts, False).get_opcodes():
        at = wanted[a].line if a < len(wanted) else line
        if what == "replace":
            problems.append((at, f"wrong words: expected {quote(s.text for s in wanted[a:b])}, "
                                 f"the shell said {quote(texts[c:d])}"))
        elif what == "delete":
            problems.append((at, f"missing: the shell never said {quote(s.text for s in wanted[a:b])}"))
        elif what == "insert":
            problems.append((line, f"extra: the shell also said {quote(texts[c:d])}"))
    if problems:
        return problems
    for step, item in zip(wanted, got):
        item.line = step.line
        times = item.times
        if item.doubled:
            problems.append((step.line, f'the trace reports "{item.text}" twice under one id'))
        elif step.interrupted and "cancelled" not in times:
            problems.append((step.line, f'"{item.text}" was not interrupted'))
        elif not step.interrupted and "cancelled" in times:
            problems.append((step.line, f'"{item.text}" was cancelled before it was finished'))
        elif not step.interrupted and not ("started" in times and "finished" in times):
            problems.append((step.line, f'"{item.text}" was announced but never finished'))
        elif "started" in times and times["started"] < times.get("queued", 0):
            problems.append((step.line, f'"{item.text}" started before it was queued'))
    return problems


class Runner:
    def __init__(self, target, keyboard, settings):
        self.target, self.keyboard, self.settings = target, keyboard, settings

    def run(self, test, keep):
        """`keep(name)` gives the path for a piece of evidence. Returns a Result."""
        recorder = trace = clock = None
        groups = group_steps(test.steps)
        origin = None
        try:
            recorder = capture.Recorder(self.settings["HEADLAND_KVM_AUDIO"])
            if groups[0].action.kind == "restart computer":
                told = time.monotonic()
                self.target.reboot()
                self._wait_for_keyboard()
                clock = Clock(self.target)
                origin = groups[0].began = groups[0].at = clock.here(0)  # the laptop's clock starts at 0 with its kernel
                trace = Trace(self.target)
                boot_note = f"the system began to load {origin - told:.1f} s after the restart was asked for"
            else:
                clock = Clock(self.target)
                boot_note = ""
            for group in groups:
                if group.action.kind == "restart shell":
                    group.began = group.at = self.target.restart_shell()
                    if trace:
                        raise RigError("a test can restart Headland only as its first step")
                    trace = Trace(self.target)
                elif group.action.kind == "press":
                    group.began, group.at = self.keyboard.press(group.action.text)
                elif group.action.kind.startswith("type"):
                    group.began, group.at = self.keyboard.type(group.action.text)
                if not self._pace(group, trace, clock):
                    break
            time.sleep(0.3)
            clock.check()
        finally:
            recording = recorder.stop() if recorder else None
            if clock:
                clock.stop()
            if trace:
                trace.stop()
            if recording:
                recording.save(keep("recording.wav"))
            if trace:
                keep("trace.jsonl").write_bytes(trace.raw)
        result = Result(test.name)
        if boot_note:
            result.notes.append(boot_note)
        self._judge(result, groups, trace, recording, clock, origin)
        left = [g for g in groups if not g.at]
        if left and not result.failures:
            # Everything came in the end, but too late for the test to wait for it.
            result.failures.append(f"line {left[0].action.line}: never reached, the shell took too long before it")
        if result.failures and not capture.screenshot(self.settings["HEADLAND_KVM_VIDEO"], keep("screen.png")):
            result.notes.append("no screenshot: the KVM's video is busy or missing")
        return result

    def _wait_for_keyboard(self):
        deadline = time.monotonic() + 20
        while not self.keyboard.connected():
            if time.monotonic() > deadline:
                raise RigError("the laptop does not see the KVM's keyboard after restarting")
            time.sleep(0.3)

    def _pace(self, group, trace, clock):
        """Wait until the expected speech is over. False when it went wrong, so the test can stop."""
        wanted = [s for s in group.expected if s.kind == "expect"]
        quiet = max([SETTLE] + [s.limit for s in group.expected if s.kind == "silence"])
        base = RESTART_LIMIT if group.action.kind.startswith("restart") else LIMIT
        deadline = max(group.at, time.monotonic()) + max([base] + [s.limit for s in wanted if s.limit]) + GRACE

        def said():
            return [u for u in collect(list(trace.events), clock)[0]
                    if u.times.get("queued", max(u.times.values())) >= group.began - 0.005]

        for count, step in enumerate(wanted, 1):
            ends = {"finished", "cancelled"} | ({"started"} if step.interrupted else set())
            while True:
                spoken = said()
                if [u.text for u in spoken[:count]] != [s.text for s in wanted[:len(spoken[:count])]]:
                    time.sleep(SETTLE)
                    return False
                if len(spoken) >= count and ends & set(spoken[count - 1].times):
                    break
                if len(spoken) >= count and "started" in spoken[count - 1].times:
                    # It is speaking: give it the time a long text needs.
                    deadline = max(deadline, spoken[count - 1].times["started"] + 3 + len(step.text) / 5)
                if time.monotonic() > deadline:
                    return False
                time.sleep(0.01)
            deadline = time.monotonic() + (step.limit or base) + GRACE
            if step.interrupted:
                time.sleep(0.45)  # let enough of it sound to recognise it
                return True       # the next action interrupts it
        time.sleep(quiet)
        return len(said()) == len(wanted)

    def _judge(self, result, groups, trace, recording, clock, origin):
        def fail(line, text):
            result.failures.append(f"line {line}: {text}")

        utterances, keys = collect(trace.events, clock)
        if trace.broken:  # a crash may leave one behind; the contract allows it
            result.notes.append(f"skipped {len(trace.broken)} broken lines in the speech trace")
        reached = [g for g in groups if g.at]
        for group, following in zip(reached, [*reached[1:], None]):
            until = following.began if following else float("inf")
            group.utterances = [u for u in utterances
                                if group.began - 0.005 <= u.times.get("queued", max(u.times.values())) < until - 0.005]
            group.keys = [k for k in keys if group.began - 0.005 <= k[0] < until - 0.005]
        result.utterances = len(utterances)

        good = []
        for group in reached:
            if group.action.kind == "press":
                # With a command key the shell traces that key first, then the combination.
                wanted, traced = traced_name(group.action.text), [name for _, name in group.keys]
                if not traced or traced[-1] != wanted:
                    fail(group.action.line, f'{group.action.text} was pressed: the trace should say "{wanted}", '
                                            f"it says {quote(traced) or 'nothing'}")
            problems = word_problems(group)
            for line, text in problems:
                fail(line, text)
            if problems or result.failures:
                break  # what follows a mistake says nothing new
            good.append(group)
        if not good:
            return
        if recording.gap() > 0.02 and origin is None:
            raise RigError(f"the recorder missed {recording.gap() * 1000:.0f} ms of sound")
        self._judge_sound(result, good, recording, fail, whole=len(good) == len(groups))

    def _judge_sound(self, result, groups, recording, fail, whole):
        first = recording.sample_at(groups[0].at)
        data = recording.data[first * capture.FRAME:]
        heard = sound.resample(sound.mono(data), capture.RATE)

        def position(moment):
            return int((recording.sample_at(moment) - first) / capture.RATE * sound.RATE)

        def moment_of(sample):
            return recording.time_of(first + sample * capture.RATE // sound.RATE)

        explained = []
        rate = None
        previous_end = 0
        for group in groups:
            spoken = iter(group.utterances)
            reference_time = group.at
            first_sound = True
            for step in group.expected:
                if step.kind == "rate":
                    rate = int(step.text)
                    continue
                base = RESTART_LIMIT if group.action.kind.startswith("restart") else LIMIT
                limit = step.limit or base
                if step.kind == "sound":
                    following = next((u.times["started"] for u in group.utterances if "started" in u.times), None)
                    end = position(following) if following else len(heard)
                    begin = max(previous_end, position(group.at))
                    found = sound.sounds(heard[begin:end])
                    if not found:
                        fail(step.line, "silence: no sound was heard here")
                        continue
                    a, b = found[0][0] + begin, found[-1][1] + begin
                    explained.append((a, b))
                    previous_end = b
                    late = moment_of(a) - group.at
                    result.notes.append(f"first sound after {late:.2f} s")
                    if late > limit:
                        fail(step.line, f"too slow: the sound came after {late:.2f} s, the limit is {limit:.2f} s")
                    continue
                if step.kind != "expect":
                    continue
                item = next(spoken)
                if "started" not in item.times:
                    continue  # interrupted before it made any sound
                started = item.times["started"]
                stopped = position(item.times["cancelled"]) if step.interrupted else None
                ref_rate, ref_data = self.target.reference(item.text, rate)
                reference = array.array("h", ref_data)
                if stopped is not None and item.times["cancelled"] - started < SHORT:
                    explained.append((position(started), position(item.times["cancelled"] + STOPS)))
                    continue
                # First, because clipping also bends the wave until it no longer matches the words.
                ended = item.times.get("finished", item.times.get("cancelled"))
                a, b = recording.sample_at(started), recording.sample_at(ended)
                flat = sound.clipped(recording.data[a * capture.FRAME:b * capture.FRAME])
                if flat > 8:
                    fail(step.line, f'"{item.text}": the sound is clipped, {flat} samples are at full scale')
                    return
                match = sound.compare(heard, reference, ref_rate, max(previous_end, position(started - BEFORE)),
                                      position(started + AFTER), position(ended + BEFORE), stopped)
                if match.problem:
                    fail(step.line, f'"{item.text}": {match.problem}')
                    return
                begin = moment_of(match.start)
                if stopped is None:
                    explained.append((match.start, match.end))
                    previous_end = match.end
                else:
                    explained.append((match.start, match.end + int(STOPS * sound.RATE)))
                    previous_end = match.end
                result.lags.append(begin - started)
                result.likeness.append(match.likeness)
                result.speeds.append(match.speed)
                delay = begin - reference_time
                if first_sound and group.action.kind == "press":
                    result.delays.append(delay)
                    result.trace_delays.append(started - group.keys[-1][0])
                if delay > limit:
                    fail(step.line, f'too slow: "{item.text}" was heard after {delay * 1000:.0f} ms, '
                                    f"the limit is {limit * 1000:.0f} ms")
                reference_time = moment_of(match.end)
                first_sound = False
        if not whole:
            return
        for a, b in sound.sounds(heard):
            # A few hundredths of a second around the words: fade-out and the filter's own edges.
            slack = sound.RATE * 6 // 100
            covered = sum(max(0, min(b, y + slack) - max(a, x - slack)) for x, y in merge(explained, slack))
            if b - a - covered > sound.RATE // 20:
                fail(groups[-1].action.line, f"a sound that nothing in the trace explains, {(b - a) / sound.RATE:.2f} s "
                                             f"long, {(moment_of(a) - groups[0].at):.2f} s into the test")


def merge(spans, slack):
    merged = []
    for a, b in sorted(spans):
        if merged and a - slack <= merged[-1][1] + slack:
            merged[-1][1] = max(merged[-1][1], b)
        else:
            merged.append([a, b])
    return merged
