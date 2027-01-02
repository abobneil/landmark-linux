"""Checks of the rig itself that need no laptop: python3 -m unittest discover -s selftest"""
import array
import math
import random
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from rig import RigError, delay, keyboard, limits, runner, script, sound, target  # noqa: E402

RATE = 22050


def babble(words, take=1, seconds=1.5):
    """Something like speech: vowels and hisses that follow each other, with a pause in the middle.

    `words` decides what is said. Another `take` says the same with other noise and pulses, as
    eSpeak NG does from one utterance to the next.
    """
    plan, noise, out = random.Random(words), random.Random(take), []
    phase, smooth = noise.random(), 0.0
    for i in range(int(RATE * seconds)):
        if i % (RATE // 8) == 0:
            pitch, hiss = plan.uniform(90, 140), plan.random() < 0.3
            shape = [plan.choice((0.05, 0.3, 1)) for _ in range(25)]
            loud = plan.uniform(0.5, 1)
        phase += pitch / RATE
        if 0.45 < i / RATE / seconds < 0.55:
            out.append(0)
        elif hiss:
            smooth = 0.5 * smooth + noise.uniform(-1, 1)
            out.append(int(3000 * loud * smooth))
        else:
            out.append(int(1500 * loud * sum(a * math.sin(2 * math.pi * phase * (n + 1)) for n, a in enumerate(shape))))
    return out


def pcm(samples):
    return array.array("h", [int(s) for s in samples]).tobytes()


def recorded(samples, before=0.3, after=0.3):
    """What the rig would hear, with a little silence on both sides."""
    return [0.0] * int(before * sound.RATE) + sound.resample(samples, RATE) + [0.0] * int(after * sound.RATE)


class Sound(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.reference, cls.words = babble(1), babble(1, take=2)

    def hear(self, samples, **options):
        return sound.compare(recorded(samples), pcm(self.reference), RATE, 1600, 4000, **options)

    def test_the_same_words_pass(self):
        for take in (1, 2, 3):
            match = self.hear(babble(1, take))
            self.assertEqual(match.problem, "")
            self.assertAlmostEqual(match.start, 2400, delta=40)

    def test_louder_or_quieter_speech_passes(self):
        self.assertEqual(self.hear([s * 0.4 for s in self.words]).problem, "")

    def test_a_tiny_speed_difference_passes(self):
        self.assertEqual(self.hear(sound.resample(self.words, 21950, RATE)).problem, "")

    def test_a_noticeable_speed_difference_fails(self):
        for rate in (20500, 23600):
            self.assertTrue(self.hear(sound.resample(self.words, rate, RATE)).problem)

    def test_silence_fails(self):
        self.assertIn("silence", self.hear([0] * len(self.words)).problem)

    def test_nearly_silent_speech_fails(self):
        self.assertIn("too quiet", self.hear([s * 0.01 for s in self.words]).problem)

    def test_a_tone_fails(self):
        tone = [9000 * math.sin(2 * math.pi * 440 * i / RATE) for i in range(len(self.words))]
        self.assertIn("not these words", self.hear(tone).problem)

    def test_other_words_fail(self):
        for words in range(2, 8):
            self.assertTrue(self.hear(babble(words)).problem)

    def test_a_different_ending_fails(self):
        half = len(self.words) * 2 // 3
        self.assertIn("stops matching", self.hear(self.words[:half] + babble(3)[half:]).problem)

    def test_a_short_dropout_fails(self):
        broken = list(self.words)
        at = int(0.3 * RATE)
        broken[at:at + RATE // 40] = [0] * (RATE // 40)
        self.assertIn("drops out", self.hear(broken).problem)

    def test_half_the_speech_fails(self):
        half = len(self.words) * 2 // 3
        self.assertIn("drops out", self.hear(self.words[:half] + [0] * half).problem)

    def test_a_stall_fails(self):
        at = int(0.3 * RATE)
        stalled = self.words[:at] + [0] * (RATE // 20) + self.words[at:]
        self.assertTrue(self.hear(stalled).problem)

    def test_interrupted_speech_counts_up_to_the_interruption(self):
        cut = self.words[:RATE // 2]
        self.assertEqual(self.hear(cut, stopped=2400 + sound.RATE // 2).problem, "")
        self.assertTrue(self.hear(cut).problem)


class Words(unittest.TestCase):
    def judge(self, wanted, said, **times):
        steps = [script.Step(n, "expect", text) for n, text in enumerate(wanted, 2)]
        group = runner.Group(script.Step(1, "press", "Down"), steps)
        usual = {"queued": 1.0, "started": 1.1, "finished": 2.0}
        group.utterances = [runner.Utterance(n, text, times or usual) for n, text in enumerate(said)]
        return " / ".join(text for _, text in runner.word_problems(group))

    def test_exact_words_pass(self):
        self.assertEqual(self.judge(["A", "B"], ["A", "B"]), "")

    def test_one_letter_fails(self):
        self.assertIn('wrong words: expected "Notes, 1 of 4"', self.judge(["Notes, 1 of 4"], ["Note, 1 of 4"]))

    def test_missing_extra_and_order(self):
        self.assertEqual(self.judge(["A", "B"], ["B"]), 'missing: the shell never said "A"')
        self.assertEqual(self.judge(["A"], ["A", "B"]), 'extra: the shell also said "B"')
        self.assertTrue(self.judge(["A", "B"], ["B", "A"]))
        self.assertIn("extra", self.judge([], ["A"]))

    def test_cancelled_or_unfinished_fails(self):
        self.assertIn("cancelled", self.judge(["A"], ["A"], queued=1, started=2, cancelled=3))
        self.assertIn("failed", self.judge(["A"], ["A"], queued=1, failed=2))
        self.assertIn("never finished", self.judge(["A"], ["A"], queued=1, started=2))

    def interrupt(self, **times):
        group = runner.Group(script.Step(1, "press", "Down"), [script.Step(2, "expect", "A", interrupted=True)])
        group.utterances, group.until = [runner.Utterance(1, "A", times)], 3.0
        return " / ".join(text for _, text in runner.word_problems(group))

    def test_only_the_key_may_interrupt(self):
        self.assertEqual(self.interrupt(queued=1, started=1.1, cancelled=3.01), "")
        self.assertIn("before the key", self.interrupt(queued=1, started=1.1, cancelled=2.5))
        self.assertIn("never started", self.interrupt(queued=1, cancelled=3.01))
        self.assertIn("not interrupted", self.interrupt(queued=1, started=1.1, finished=2))

    def test_held_words_go_on_after_the_next_key(self):
        group = runner.Group(script.Step(1, "press", "Down"), [script.Step(2, "expect", "A", paused=True)])
        group.until = 3.0
        for times, right in (({"queued": 1, "started": 1.1, "finished": 6}, True),
                             ({"queued": 1, "started": 1.1, "finished": 2}, False),
                             ({"queued": 1, "started": 1.1, "cancelled": 3.1}, False), ({"queued": 1}, False)):
            group.utterances = [runner.Utterance(1, "A", times)]
            self.assertEqual(not runner.word_problems(group), right)

    def test_unspoken_words_are_dropped_before_they_begin(self):
        group = runner.Group(script.Step(1, "restart shell"), [script.Step(2, "expect", "A", unspoken=True)])
        group.until = 2.0
        for times, right in (({"queued": 1, "cancelled": 2}, True), ({"queued": 1}, False),
                             ({"queued": 1, "cancelled": 1.5}, False),
                             ({"queued": 1, "started": 1.5, "cancelled": 2}, False)):
            group.utterances = [runner.Utterance(1, "A", times)]
            self.assertEqual(not runner.word_problems(group), right)


class Startup(unittest.TestCase):
    """The startup sound in front of the words, judged from a made-up recording."""

    def judge(self, peak=9000, length=0.27, extra=0.0):
        reference = babble(1)
        rate = runner.capture.RATE
        beep = [peak * math.sin(2 * math.pi * 440 * i / rate) for i in range(int(rate * length))]
        silence = [0.0] * (rate // 2)
        more = sound.resample(babble(2, seconds=extra), RATE, rate) if extra else []
        before = silence + beep + silence + more + silence
        speech = sound.resample(babble(1, take=2), RATE, rate)
        samples = before + speech + silence
        data = runner.array.array("h", [int(s) for s in samples for _ in (0, 1)]).tobytes()
        steps = [script.Step(1, "restart shell"), script.Step(2, "sound", limit=3.0), script.Step(3, "expect", "A", 9.0)]
        group = runner.Group(steps[0], steps[1:])
        begun = len(before) / rate
        group.utterances = [runner.Utterance(1, "A", {"started": begun, "finished": begun + len(speech) / rate})]
        recording = mock.Mock(data=data, sample_at=lambda t: int(t * rate), time_of=lambda s: s / rate)
        made = runner.Runner(mock.Mock(reference=lambda *_, **__: (RATE, runner.array.array("h", reference).tobytes())), None, {})
        result = runner.Result("x")
        made._judge_sound(result, [group], recording, lambda _, text: result.failures.append(text), {}, whole=True)
        return " / ".join(result.failures)

    def test_a_short_sound_passes(self):
        self.assertEqual(self.judge(), "")

    def test_an_inaudible_sound_fails(self):
        self.assertIn("too quiet", self.judge(peak=75))

    def test_untraced_words_are_no_startup_sound(self):
        self.assertIn("nothing in the trace explains", self.judge(extra=1.0))
        self.assertIn("nothing in the trace explains", self.judge(length=0.65))


class Held(unittest.TestCase):
    """Words that a key holds and another one lets go on, judged from a made-up recording."""

    def judge(self, skipped=0.0, again=2, stops=True):
        rate, speech = RATE, babble(1, take=again)
        at = int(0.6 * rate)  # into the words
        quiet = [0.0] * rate
        held = quiet * 2 if stops else speech[at:at + rate // 2] + quiet * 2
        samples = quiet + speech[:at] + held + speech[at + int(skipped * rate):] + quiet
        go_on = 1 + 0.6 + len(held) / rate
        data = runner.array.array("h", [int(s) for s in samples for _ in (0, 1)]).tobytes()
        test = script.parse('Test: x\nrestart Headland\nexpect paused "A"\npress Shift\n'
                            'expect silence for 1 second\npress Shift\nexpect the rest')
        groups = runner.group_steps(test.steps)
        for group, began in zip(groups, (0.9, 1.6, go_on)):
            group.began = group.at = began
            group.keys = [(began, "shift")]
        groups[0].utterances = [runner.Utterance(1, "A", {"started": 1.0, "finished": go_on + 0.9})]
        recording = mock.Mock(data=data, sample_at=lambda t: int(t * rate), time_of=lambda s: s / rate)
        reference = lambda *_, **__: (RATE, pcm(babble(1)))  # noqa: E731
        made, result = runner.Runner(mock.Mock(reference=reference), None, {}), runner.Result("x")
        with mock.patch.object(runner.capture, "RATE", rate):
            made._judge_sound(result, groups, recording, lambda _, text: result.failures.append(text), {}, whole=True)
        return " / ".join(result.failures)

    def test_words_that_go_on_where_they_were_pass(self):
        self.assertEqual(self.judge(), "")

    def test_words_that_are_lost_fail(self):
        self.assertIn("the rest of the words", self.judge(skipped=0.5))

    def test_words_that_are_not_held_fail(self):
        self.assertIn("went on", self.judge(stops=False))


class Chosen(unittest.TestCase):
    def test_settings_come_before_the_first_step(self):
        read = lambda line: script.parse(f"Test: x\n{line}\nrestart Headland").settings  # noqa: E731
        self.assertEqual(read(""), {})
        self.assertIsNone(read("Settings: none"))
        self.assertEqual(read("Settings: rate=300, volume=20"), {"rate": "300", "volume": "20"})
        for wrong in ("Settings: fast", "Settings:", "Settings: rate="):
            with self.assertRaisesRegex(script.ScriptError, "line 2"):
                read(wrong)
        with self.assertRaisesRegex(script.ScriptError, "line 3"):
            script.parse("Test: x\nrestart Headland\nSettings: rate=300")

    def test_held_words_need_their_rest(self):
        for lines in ('expect paused "A"\npress Shift', 'expect "A"\npress Shift\nexpect the rest'):
            with self.assertRaises(script.ScriptError):
                script.parse("Test: x\nrestart Headland\n" + lines)


class KeyToSound(unittest.TestCase):
    bench = delay.BenchDelay(key=0.004, recording=0.010, doubt=0.001)

    def judge(self, *own, count=20):
        delays = [value / 1000 + self.bench.total for value in own]
        return runner.judge_key_to_sound((delays * count)[:max(count, len(own))], self.bench)[0]

    def test_the_bench_is_taken_off_and_the_limit_holds(self):
        self.assertEqual(limits.KEY_TO_SOUND, 0.050)
        self.assertEqual(self.judge(40), "")
        self.assertIn("too slow", self.judge(51))

    def test_one_slow_press_in_twenty_is_allowed_and_two_are_not(self):
        self.assertEqual(self.judge(*[20] * 19, 80), "")
        self.assertIn("too slow", self.judge(*[20] * 18, 80, 80))

    def test_too_few_presses_or_too_close_is_no_pass(self):
        self.assertIn("only 19", self.judge(20, count=19))
        self.assertIn("too close", self.judge(49.5))

    def test_a_single_press(self):
        def problem(own, doubt=0):
            return runner.judge_press(own / 1000 + self.bench.total, self.bench, doubt)[0]
        self.assertEqual(problem(38, 0.01), "")
        self.assertIn("too close", problem(42, 0.01))
        self.assertIn("too slow", problem(172))

    def test_an_impossible_bench_delay_is_a_rig_problem(self):
        with self.assertRaisesRegex(RigError, "measured wrongly"):
            self.judge(20, -1)


class TraceFile(unittest.TestCase):
    def finish(self, raw):
        trace = target.Trace.__new__(target.Trace)
        trace.target = mock.Mock(trace_path="/t", root=lambda _: raw)
        trace.finish()
        return trace

    def lines(self, *numbers):
        return b"".join(b'{"seq":%d,"t_ms":1,"event":"key","key":"a"}\n' % n for n in numbers)

    def test_a_broken_line_is_skipped_and_counted(self):
        trace = self.finish(self.lines(1) + b'{"seq":2,"t_m\n' + self.lines(3))
        self.assertEqual((len(trace.events), len(trace.broken)), (2, 1))

    def test_a_lost_line_is_noticed(self):
        with self.assertRaisesRegex(RigError, "missing"):
            self.finish(self.lines(1, 2, 4))


class Scripts(unittest.TestCase):
    def test_every_test_file_can_be_read(self):
        folder = Path(__file__).resolve().parent.parent
        for path in [*folder.glob("tests/*.test"), *folder.glob("standin/*.test")]:
            self.assertTrue(script.parse(path.read_text(), path.name).steps)

    def test_a_mistake_names_its_line(self):
        for line in ("expct \"x\"", "press Banana", "expect Notes", 'type "é"'):
            with self.assertRaisesRegex(script.ScriptError, "line 3"):
                script.parse(f"Test: x\nrestart Headland\n{line}")

    def test_lines_that_would_not_be_checked_are_refused(self):
        for lines in ('expect interrupted "A"\nexpect "B"', 'expect "A"\nrestart Headland', 'expect unspoken "A"\npress Down',
                      'expect "A"\nexpect a sound', 'expect silence for 1 second\nexpect "A"',
                      'expect the screen off\nexpect "A"', 'expect silence for 1 second\nexpect a sound',
                      'expect "A"\nexpect "B" within the key to sound limit', 'expect "A"\nexpect interrupted "B"'):
            with self.assertRaisesRegex(script.ScriptError, "line 4"):
                script.parse("Test: x\nrestart Headland\n" + lines)

    def test_limits(self):
        steps = script.parse('Test: x\nrestart Headland\nexpect "A" within 250 milliseconds\n'
                             'expect interrupted "B" within 2 seconds\npress Down').steps
        self.assertEqual([s.limit for s in steps], [None, 0.25, 2.0, None])


class FakePort:
    """A CH9329 that sends unprompted status frames before, after and instead of its answers."""

    def __init__(self, noise, deaf=0):
        self.noise, self.deaf, self.out, self.sent = noise, deaf, b"", []

    def write(self, data):
        self.sent.append(data)
        if self.deaf:
            self.deaf -= 1
            return
        self.out += self.noise + keyboard.frame(data[3] | 0x80, b"\0\1\0") + self.noise

    def read(self, count):
        data, self.out = self.out[:count], self.out[count:]
        return data

    def reset_input_buffer(self):
        self.out = b""


class Keys(unittest.TestCase):
    def board(self, **options):
        board = keyboard.Keyboard.__new__(keyboard.Keyboard)
        board.port = FakePort(**options)
        return board

    def test_status_frames_and_rubbish_are_skipped(self):
        board = self.board(noise=b"\x00\x57" + keyboard.frame(0x81, b"\0" * 8), deaf=1)
        board.press("Down", hold=0)
        self.assertEqual(board.port.sent[-1], keyboard.frame(2, bytes(8)))

    def test_insert_is_an_ordinary_key_held_first(self):
        board = self.board(noise=b"")
        board.press("Insert+Tab", hold=0)
        self.assertEqual([tuple(f[5:9]) for f in board.port.sent], [(0, 0, 0x49, 0), (0, 0, 0x49, 0x2B), (0,) * 4])

    def test_keys_go_down_in_the_order_written(self):
        board = self.board(noise=b"")
        board.press("Insert+Control+Up", hold=0)
        self.assertEqual([tuple(f[5:9]) for f in board.port.sent],
                         [(0, 0, 0x49, 0), (1, 0, 0x49, 0), (1, 0, 0x49, 0x52), (0,) * 4])

    def test_names_in_the_trace(self):
        self.assertEqual(keyboard.traced_names("Insert+Ctrl+Up"), ["insert", "insert+control", "insert+control+up"])
        self.assertEqual(keyboard.traced_names("Caps Lock+Tab"), ["capslock", "capslock+tab"])

    def test_closing_a_keyboard_that_is_gone(self):
        board = self.board(noise=b"")
        board.port = mock.Mock(write=mock.Mock(side_effect=OSError))
        board.close()
        board.port.close.assert_called_once()


class Whole(unittest.TestCase):
    """A whole run with everything but the judgement replaced."""

    def test_a_test_that_stops_early_never_passes(self):
        made = runner.Runner(None, None, {"HEADLAND_KVM_AUDIO": "", "HEADLAND_KVM_VIDEO": ""})
        made.target = mock.Mock(restart_shell=lambda wait: 1.0)
        made._pace = lambda *_: False
        made._judge = lambda *_: None
        test = script.parse('Test: x\nrestart Headland\nexpect "A"\npress Down\nexpect "B"')
        with mock.patch.multiple(runner, Clock=mock.Mock(), Trace=mock.Mock(return_value=mock.Mock(raw=b"", events=[]))), \
                mock.patch.multiple(runner.capture, Recorder=mock.Mock(), screenshot=mock.Mock()), \
                mock.patch.object(runner.time, "sleep"):
            result = made.run(test, lambda name: mock.Mock())
        self.assertEqual(len(result.failures), 1)
        self.assertIn("line 4: never reached", result.failures[0])


if __name__ == "__main__":
    unittest.main()
