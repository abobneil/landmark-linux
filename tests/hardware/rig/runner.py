"""Runs one test: presses the keys, follows the trace, records the sound, then judges all of it."""
import array
import difflib
import json
import time
from dataclasses import dataclass, field

from . import RigError, capture, delay, limits, sound
from .keyboard import traced_names
from .script import ACTIONS
from .target import Clock, Trace, Watch

LIMIT = 0.5          # seconds from a key press (or the end of the last speech) to the next sound
RESTART_LIMIT = 5.0
GRACE = 2.0          # how much longer to wait, so that "too slow" can be told from "missing"
SETTLE = 0.4         # quiet time after the last expected speech, in which an extra one shows up
BEFORE, AFTER = 0.05, 0.7   # the sound begins this much around the moment the trace says it started
INTO_SOUND = 0.1     # how far into a sound the key is pressed that interrupts it
STOPS = 0.15         # interrupted speech has to be silent this long after the key press
SIGNAL = 0.35         # the startup sound is no longer than this


@dataclass
class Utterance:
    id: int
    text: str
    times: dict = field(default_factory=dict)  # event -> time on this computer's clock
    there: dict = field(default_factory=dict)  # event -> time on the laptop's clock
    doubled: bool = False
    line: int = 0


@dataclass
class Group:
    """One action and everything that is expected before the next action."""
    action: object
    expected: list = field(default_factory=list)
    began: float = 0.0  # when its first key was sent, and its last one: Insert, then Tab
    at: float = 0.0
    until: float = float("inf")  # when the next action began
    utterances: list = field(default_factory=list)
    keys: list = field(default_factory=list)
    screen_problems: list = field(default_factory=list)  # (line, text)
    watch: object = None  # saw the screen from before the action on, if it has to be off
    done: bool = False    # everything that was expected came and was looked at


@dataclass
class Result:
    name: str
    failures: list = field(default_factory=list)
    delays: list = field(default_factory=list)        # key press to sound, seconds, heard at the KVM
    trace_delays: list = field(default_factory=list)  # key in the shell to "started", seconds
    lags: list = field(default_factory=list)          # "started" in the trace to sound at the KVM, seconds
    silences: list = field(default_factory=list)      # key press to the end of the old words, seconds
    key_delays: list = field(default_factory=list)    # key sent to the KVM to key in the trace, seconds
    differences: list = field(default_factory=list)   # from the reference speech in dB, worst piece of each
    speeds: list = field(default_factory=list)        # how much slower than the reference it played
    boot_to_speech: list = field(default_factory=list)  # kernel start to the first spoken sound, seconds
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
        item.there[event["event"]] = event["t_ms"] / 1000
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
        elif step.failed != ("failed" in times):
            problems.append((step.line, f'"{item.text}" ' + ("should have failed but did not" if step.failed else
                                                             "failed: the shell could not speak it")))
        elif step.failed:
            continue
        elif step.paused and ("cancelled" in times or "started" not in times):
            problems.append((step.line, f'"{item.text}" should have been held, and not dropped'))
        elif step.paused and times.get("finished", float("inf")) < group.until:
            problems.append((step.line, f'"{item.text}" was over before the key that should hold it was pressed'))
        elif step.unspoken and ("started" in times or "cancelled" not in times):
            problems.append((step.line, f'"{item.text}" should have been dropped before it began'))
        elif step.unspoken and times["cancelled"] >= group.until - 0.005:
            continue
        elif step.interrupted and "cancelled" not in times:
            problems.append((step.line, f'"{item.text}" was not interrupted'))
        elif step.interrupted and "started" not in times:
            problems.append((step.line, f'"{item.text}" was announced but never started'))
        elif (step.interrupted or step.unspoken) and times["cancelled"] < group.until - 0.005:
            problems.append((step.line, f'"{item.text}" was cancelled before the key that should interrupt it was pressed'))
        elif not step.interrupted and "cancelled" in times:
            problems.append((step.line, f'"{item.text}" was cancelled before it was finished'))
        elif not step.interrupted and not ("started" in times and "finished" in times):
            problems.append((step.line, f'"{item.text}" was announced but never finished'))
        elif "started" in times and times["started"] < times.get("queued", 0):
            problems.append((step.line, f'"{item.text}" started before it was queued'))
    return problems


def watch_problems(group):
    """The screen has to be off before the words begin, because they may say so."""
    begun = [u.there["started"] for u in group.utterances if "started" in u.there]
    if not group.watch or not begun:
        return []
    line = next(s.line for s in group.expected if s.text == "the screen off")
    problem = group.watch.problem(begun[-1])
    return [(line, problem)] if problem else []


class Runner:
    def __init__(self, target, keyboard, settings):
        self.target, self.keyboard, self.settings = target, keyboard, settings
        self.bench = None  # what the test bench adds to a delay, once it is measured

    def run(self, test, keep):
        """`keep(name)` gives the path for a piece of evidence. Returns a Result."""
        recorder = trace = clock = None
        groups = group_steps(test.steps)
        origin = None
        chosen = test.settings or {}
        # Words a minute and pitch, as far as they are not the usual ones.
        self.manner = {name: int(chosen[name]) for name in ("rate", "pitch") if name in chosen}
        before = dict(self.manner)
        if any(s.kind == "key to sound" or s.key_limit for s in test.steps) and not self.bench:
            self.bench = delay.measure(self.target, self.keyboard, self.settings)
        self._prepare_references(test.steps, before)  # now, so that the laptop is idle while it is listened to
        self.target.prepare(test.settings)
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
                if any(s.text == "the screen off" for s in group.expected) and group.action.kind != "restart computer":
                    group.watch = Watch(self.target)
                if group.action.kind == "restart shell":
                    cut = any(s.kind == "sound" and s.interrupted for s in group.expected)
                    group.began = group.at = self.target.restart_shell(wait=not cut)
                    if trace:
                        raise RigError("a test can restart Headland only as its first step")
                    trace = Trace(self.target)
                elif group.action.kind == "press":
                    group.began, group.at = self.keyboard.press(group.action.text)
                elif group.action.kind == "type":
                    group.began, group.at = self.keyboard.type(group.action.text)
                group.done = self._pace(group, trace, clock, recorder)
                if group.watch:
                    group.watch.stop()
                if not group.done:
                    break
            time.sleep(0.3)
            clock.check()
            trace.finish()
        finally:
            recording = recorder.stop() if recorder else None
            for group in groups:
                if group.watch:
                    group.watch.stop()
            if clock:
                clock.stop()
            if trace:
                trace.stop()
            if recording:
                recording.save(keep("recording.wav"))
            if trace:
                keep("trace.jsonl").write_bytes(trace.raw)
            if trace and clock and recording:
                times = [{**e, "recording_s": round(recording.sample_at(clock.here(e["t_ms"] / 1000)) / capture.RATE, 3)}
                         for e in trace.events]
                keep("timeline.json").write_text(json.dumps(times, indent=1))
        result = Result(test.name)
        if boot_note:
            result.notes.append(boot_note)
        self._judge(result, groups, trace, recording, clock, origin, before)
        left = [g for g in groups if not g.done]
        if left and not result.failures:
            # Everything came in the end, but too late for the test to wait for it.
            result.failures.append(f"line {left[0].action.line}: not all that comes after this could be checked, "
                                   "the shell took too long")
        if result.failures and not capture.screenshot(self.settings["HEADLAND_KVM_VIDEO"], keep("screen.png")):
            result.notes.append("no screenshot: the KVM's video is busy or missing")
        return result

    def _prepare_references(self, steps, manner):
        manner = dict(manner)
        for step in steps:
            if step.kind in ("rate", "pitch"):
                manner[step.kind] = int(step.text)
            elif step.kind == "expect" and not (step.failed or step.unspoken or step.unheard):
                self.target.reference(step.text, **manner)

    def _wait_for_keyboard(self):
        deadline = time.monotonic() + 20
        while not self.keyboard.connected():
            if time.monotonic() > deadline:
                raise RigError("the laptop does not see the KVM's keyboard after restarting")
            time.sleep(0.3)

    def _pace(self, group, trace, clock, recorder):
        """Wait until the expected speech is over. False when it went wrong, so the test can stop."""
        wanted = [s for s in group.expected if s.kind == "expect"]
        self.manner.update({s.kind: int(s.text) for s in group.expected if s.kind in ("rate", "pitch")})
        for step in group.expected:
            if step.kind == "rest" and not self._rest(trace, clock):
                return False
            if step.kind == "sound" and step.interrupted:
                return self._into_sound(recorder, group.at, step.limit or LIMIT)
        quiet = max([SETTLE] + [s.limit for s in group.expected if s.kind == "silence"])
        base = RESTART_LIMIT if group.action.kind.startswith("restart") else LIMIT
        deadline = max(group.at, time.monotonic()) + max([base] + [s.limit for s in wanted if s.limit]) + GRACE

        def said():
            return [u for u in collect(list(trace.events), clock)[0]
                    if u.times.get("queued", max(u.times.values())) >= group.began - 0.005]

        for count, step in enumerate(wanted, 1):
            ends = {"started", "failed"} if step.interrupted or step.paused else {"finished", "cancelled", "failed"}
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
            coming = wanted[count].limit if count < len(wanted) else None
            deadline = time.monotonic() + (coming or base) + GRACE
            if step.interrupted or step.paused:
                # Let enough of it sound to recognise it. The next action then interrupts a loud part.
                rate, data = self.target.reference(step.text, **self.manner)
                moment = sound.loud_moment(data, rate, 0.45)
                begun = spoken[count - 1].times.get("started", time.monotonic())
                time.sleep(max(0.0, begun + moment - time.monotonic()))
                return True
        time.sleep(quiet)
        for step in group.expected:
            if step.kind == "screen" and (problem := self.target.screen_problem(step.text)):
                group.screen_problems.append((step.line, problem))
        return len(said()) == len(wanted)

    def _rest(self, trace, clock):
        """Wait until all words are over that were held. False when they do not go on."""
        deadline = time.monotonic() + 15
        while any(not {"finished", "cancelled", "failed"} & set(u.times) for u in collect(list(trace.events), clock)[0]):
            if time.monotonic() > deadline:
                return False
            time.sleep(0.01)
        time.sleep(SETTLE)
        return True

    def _into_sound(self, recorder, since, limit):
        """Wait until the sound that the next key interrupts has begun. False when none came."""
        while (begun := recorder.first_sound(since, sound.TOO_QUIET)) is None:
            if time.monotonic() > since + limit + GRACE:
                return False
            time.sleep(0.005)
        if time.monotonic() > begun + INTO_SOUND:
            raise RigError("the sound was noticed too late to press a key in the middle of it")
        time.sleep(max(0.0, begun + INTO_SOUND - time.monotonic()))
        return True

    def _judge(self, result, groups, trace, recording, clock, origin, manner):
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
            group.until = until
            group.keys = [k for k in keys if group.began - 0.005 <= k[0] < until - 0.005]
        result.utterances = len(utterances)

        good = []
        for group in reached:
            if group.action.kind == "press":
                wanted = [] if group.action.elsewhere else traced_names(group.action.text)
                traced = [name for _, name in group.keys]
                if traced != wanted:
                    fail(group.action.line, f"{group.action.text} was pressed: the trace should say {quote(wanted)}, "
                                            f"it says {quote(traced) or 'nothing'}")
            problems = word_problems(group) + group.screen_problems + watch_problems(group)
            for line, text in problems:
                fail(line, text)
            if problems or result.failures:
                break  # what follows a mistake says nothing new
            good.append(group)
        if not good:
            return
        # While the laptop restarts, its sound comes and goes. From its first words on it may not.
        listening = min((min(u.times.values()) for u in good[0].utterances), default=good[0].at)
        missed = recording.gap(listening if origin is not None else 0)
        if missed > 0.02:
            raise RigError(f"the recorder missed {missed * 1000:.0f} ms of sound")
        self._judge_sound(result, good, recording, fail, manner, whole=len(good) == len(groups))
        if origin is not None and good[0].utterances and result.lags:
            # By the laptop's own clock, which starts with the kernel: ours cannot tell how that
            # clock was set right before the network came up.
            first = good[0].utterances[0]
            result.boot_to_speech.append(first.there["started"] + result.lags[0])
        last = groups[-1].expected[-1] if groups[-1].expected else None
        if last and last.kind == "key to sound" and not result.failures:
            problem, summary = judge_key_to_sound(result.delays, self.bench)
            result.notes.append(summary)
            if problem:
                fail(last.line, problem)

    def _judge_sound(self, result, groups, recording, fail, manner, whole):
        first = recording.sample_at(groups[0].at)
        data = recording.data[first * capture.FRAME:]
        heard = sound.resample(sound.mono(data), capture.RATE)

        def position(moment):
            return int((recording.sample_at(moment) - first) / capture.RATE * sound.RATE)

        def moment_of(sample):
            return recording.time_of(first + sample * capture.RATE // sound.RATE)

        explained = []
        manner = dict(manner)
        held = None  # the reference for the words that wait, and how much of it was heard
        previous_end = 0
        interrupting = False  # whether this group cuts off the words of the one before
        for group, following in zip(groups, [*groups[1:], None]):
            spoken = iter(group.utterances)
            reference_time = group.at
            if interrupting and not group.utterances:
                # Nothing new is said, so the recording shows exactly when the old words end.
                after = heard[position(group.began):position(group.began + 1)]
                spoke = [b for _, b in sound.sounds(after, shortest=1, join=1)]
                result.silences.append(max(spoke, default=0) / sound.RATE)
                if result.silences[-1] > STOPS:
                    fail(group.action.line, f"the old words went on for {result.silences[-1] * 1000:.0f} ms "
                                            f"after {group.action.text} was pressed")
                    return
            first_sound = True
            for step in group.expected:
                if step.kind in ("rate", "pitch"):
                    manner[step.kind] = int(step.text)
                    continue
                if step.kind == "rest":
                    rate, data, heard_to = held
                    # Nobody knows to the millisecond where they were held, so a little is left out.
                    rest = sound.after(data, rate, heard_to / sound.RATE + 0.15)
                    match = sound.compare(heard, rest, rate, position(group.at), position(group.at + LIMIT + 0.3))
                    if match.problem:
                        fail(step.line, f"the rest of the words: {match.problem}")
                        return
                    explained.append((position(group.at), match.end))
                    previous_end = match.end
                    continue
                base = RESTART_LIMIT if group.action.kind.startswith("restart") else LIMIT
                limit = step.limit or base
                if step.kind == "sound":
                    begins = next((u.times["started"] for u in group.utterances if "started" in u.times), None)
                    end = position(begins or min(group.until, recording.time_of(len(recording.data) // capture.FRAME)))
                    begin = max(previous_end, position(group.at))
                    found = sound.sounds(heard[begin:end])
                    if not found:
                        fail(step.line, "silence: no sound was heard here")
                        continue
                    # One short sound. Anything after it is for the trace to explain.
                    a, b = found[0][0] + begin, min(found[0][1], found[0][0] + int(SIGNAL * sound.RATE)) + begin
                    if max(map(abs, heard[a:b])) < sound.TOO_QUIET:
                        fail(step.line, "the sound here is far too quiet")
                        return
                    if step.interrupted:  # it may go on for a while after the key press
                        explained.append((a, a + int(SIGNAL * sound.RATE)))
                    else:
                        explained.append((a, b))
                    previous_end = b
                    late = moment_of(a) - group.at
                    if step.key_limit:
                        problem, summary = judge_press(late, self.bench, 0)
                        result.notes.append(summary)
                        if problem:
                            fail(step.line, problem)
                        continue
                    result.notes.append(f"first sound after {late:.2f} s")
                    if late > limit:
                        fail(step.line, f"too slow: the sound came after {late:.2f} s, the limit is {limit:.2f} s")
                    continue
                if step.kind != "expect":
                    continue
                item = next(spoken)
                if step.failed or step.unspoken:
                    continue
                started = item.times["started"]
                if step.unheard:
                    a, b = position(started), position(item.times["finished"])
                    if max(map(abs, heard[a:b]), default=0) >= sound.AUDIBLE:
                        fail(step.line, f'"{item.text}" was heard on this sound device')
                        return
                    late = started - reference_time
                    if late > limit:
                        fail(step.line, f'too slow: "{item.text}" began after {late:.2f} s, the limit is {limit:.2f} s')
                    # The device before it may still play the sound that says: wait.
                    explained.append((position(group.at), position(group.at + SIGNAL)))
                    previous_end, first_sound = b, False
                    reference_time = item.times["finished"]
                    continue
                stopped = None
                if step.interrupted:
                    stopped = position(item.times["cancelled"])
                elif step.paused:
                    stopped = position(following.keys[-1][0])
                ref_rate, ref_data = self.target.reference(item.text, **manner)
                # First, because clipping also bends the wave until it no longer matches the words.
                ended = item.times.get("finished", item.times.get("cancelled"))
                a, b = recording.sample_at(started), recording.sample_at(ended)
                flat = sound.clipped(recording.data[a * capture.FRAME:b * capture.FRAME])
                if flat > 8:
                    fail(step.line, f'"{item.text}": the sound is clipped, {flat} samples are at full scale')
                    return
                match = sound.compare(heard, ref_data, ref_rate, max(previous_end, position(started - BEFORE)),
                                      position(started + AFTER), stopped or position(ended + BEFORE), stopped)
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
                    held = (ref_rate, ref_data, match.end - match.start) if step.paused else held
                if match.alone:
                    result.lags.append(moment_of(match.onset) - started)
                result.differences.append(match.difference)
                if match.end - match.start > 2 * sound.RATE:  # shorter ones cannot be measured well
                    result.speeds.append(match.speed)
                delay = begin - reference_time
                if step.key_limit:
                    # Right after another sound the beginning is known only from the bands.
                    exact = delay if match.alone else moment_of(match.near) - reference_time
                    problem, summary = judge_press(exact, self.bench, 0 if match.alone else 0.01)
                    result.notes.append(summary)
                    if problem:
                        fail(step.line, f'"{item.text}": {problem}')
                elif first_sound and group.keys and match.alone:
                    result.delays.append(delay)
                    result.key_delays.append(group.keys[-1][0] - group.at)
                    result.trace_delays.append(started - group.keys[-1][0])
                if delay > limit:
                    fail(step.line, f'too slow: "{item.text}" was heard after {delay * 1000:.0f} ms, '
                                    f"the limit is {limit * 1000:.0f} ms")
                reference_time = moment_of(match.end)
                first_sound = False
            interrupting = any(step.interrupted or step.paused for step in group.expected)
        if not whole:
            return
        for a, b in sound.sounds(heard):
            # A few hundredths of a second around the words: fade-out and the filter's own edges.
            slack = sound.RATE * 6 // 100
            covered = sum(max(0, min(b, y + slack) - max(a, x - slack)) for x, y in merge(explained, slack))
            if b - a - covered > sound.RATE // 20:
                fail(groups[-1].action.line, f"a sound that nothing in the trace explains, {(b - a) / sound.RATE:.2f} s "
                                             f"long, {(moment_of(a) - groups[0].at):.2f} s into the test")


def judge_press(delay, bench, doubt):
    """(problem or "", summary) for a single key press, measured through the bench."""
    own, limit, doubt = delay - bench.total, limits.KEY_TO_SOUND, doubt + bench.doubt
    summary = f"key to sound in the shell itself: {own * 1000:.0f} ms, exact to {doubt * 1000:.0f} ms"
    if own > limit:
        return f"too slow: key to sound takes {own * 1000:.0f} ms, the limit is {limit * 1000:.0f} ms", summary
    if own + doubt > limit:
        return f"key to sound takes {own * 1000:.0f} ms, too close to the limit to be sure", summary
    return "", summary


def judge_key_to_sound(delays, bench):
    """(problem or "", summary) for the delays of single key presses, measured through the bench."""
    if len(delays) < limits.KEY_TO_SOUND_PRESSES:
        return f"only {len(delays)} presses could be measured, it takes {limits.KEY_TO_SOUND_PRESSES}", "no result"
    own = [d - bench.total for d in delays]
    if min(own) <= 0:
        raise RigError(f"the test bench cannot add {bench.total * 1000:.0f} ms when a whole press to sound took "
                       f"{min(delays) * 1000:.0f} ms, so its own delay was measured wrongly")
    reached, limit = delay.percentile(own, 95), limits.KEY_TO_SOUND
    summary = (f"key to sound in the shell itself: 95th percentile {reached * 1000:.1f} ms, median "
               f"{delay.percentile(own, 50) * 1000:.1f} ms, worst {max(own) * 1000:.1f} ms, {len(own)} presses, "
               f"each exact to {bench.doubt * 1000:.1f} ms. The limit is {limit * 1000:.0f} ms. The test bench adds "
               f"{bench.key * 1000:.1f} ms before the key and {bench.recording * 1000:.1f} ms after the sound.")
    if reached > limit:
        return f"too slow: key to sound takes {reached * 1000:.1f} ms, the limit is {limit * 1000:.0f} ms", summary
    if reached + bench.doubt > limit:
        return (f"key to sound takes {reached * 1000:.1f} ms, too close to the limit of {limit * 1000:.0f} ms "
                f"to be sure with an exactness of {bench.doubt * 1000:.1f} ms"), summary
    return "", summary


def merge(spans, slack):
    merged = []
    for a, b in sorted(spans):
        if merged and a - slack <= merged[-1][1] + slack:
            merged[-1][1] = max(merged[-1][1], b)
        else:
            merged.append([a, b])
    return merged
