"""Checks of the rig itself that need no laptop: python3 -m unittest discover -s selftest"""
import math
import random
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from rig import keyboard, runner, script, sound  # noqa: E402

RATE = 22050


def babble(seed, seconds=1.5):
    """Something like speech: a voice whose pitch and loudness wander, with a pause in the middle."""
    source, phase, out = random.Random(seed), 0.0, []
    pitch, loud = 120.0, 0.5
    for i in range(int(RATE * seconds)):
        if i % 1000 == 0:
            pitch, loud = source.uniform(90, 200), source.uniform(0.3, 1)
            shape = [source.random() for _ in range(12)]
        phase += pitch / RATE
        level = 0 if 0.45 < i / RATE / seconds < 0.55 else loud
        out.append(int(3000 * level * sum(a * math.sin(2 * math.pi * phase * (n + 1)) for n, a in enumerate(shape))))
    return out


def recorded(samples, before=0.3, after=0.3):
    """What the rig would hear, with a little silence on both sides."""
    return [0.0] * int(before * sound.RATE) + sound.resample(samples, RATE) + [0.0] * int(after * sound.RATE)


class Sound(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.words = babble(1)

    def hear(self, samples, **options):
        return sound.compare(recorded(samples), self.words, RATE, 1600, 4000, **options)

    def test_the_same_speech_passes(self):
        match = self.hear(self.words)
        self.assertEqual(match.problem, "")
        self.assertAlmostEqual(match.start, 2400, delta=30)

    def test_louder_or_quieter_speech_passes(self):
        self.assertEqual(self.hear([s * 0.4 for s in self.words]).problem, "")

    def test_a_tiny_speed_difference_passes_and_is_measured(self):
        match = self.hear(sound.resample(self.words, 22000, RATE))
        self.assertEqual(match.problem, "")
        self.assertAlmostEqual(match.speed, 0.0023, delta=0.001)

    def test_a_noticeable_speed_difference_fails(self):
        self.assertTrue(self.hear(sound.resample(self.words, 21000, RATE)).problem)

    def test_silence_fails(self):
        self.assertIn("silence", self.hear([0] * len(self.words)).problem)

    def test_nearly_silent_speech_fails(self):
        self.assertIn("too quiet", self.hear([s * 0.01 for s in self.words]).problem)

    def test_a_tone_fails(self):
        tone = [9000 * math.sin(2 * math.pi * 440 * i / RATE) for i in range(len(self.words))]
        self.assertIn("not these words", self.hear(tone).problem)

    def test_other_words_fail(self):
        self.assertIn("not these words", self.hear(babble(2)).problem)

    def test_a_different_ending_fails(self):
        half = len(self.words) * 2 // 3
        self.assertIn("stops matching", self.hear(self.words[:half] + babble(3)[half:]).problem)

    def test_a_short_dropout_fails(self):
        broken = list(self.words)
        at = int(0.32 * RATE)
        broken[at:at + RATE // 33] = [0] * (RATE // 33)
        self.assertIn("drops out", self.hear(broken).problem)

    def test_a_stall_fails(self):
        at = int(0.3 * RATE)
        stalled = self.words[:at] + [0] * (RATE // 20) + self.words[at:]
        self.assertTrue(self.hear(stalled).problem)

    def test_interrupted_speech_counts_up_to_the_interruption(self):
        cut = self.words[:RATE // 2]
        self.assertEqual(self.hear(cut, stopped=2400 + sound.RATE // 2).problem, "")
        self.assertIn("drops out", self.hear(cut).problem)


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
        self.assertIn("never finished", self.judge(["A"], ["A"], queued=1, started=2))


class Scripts(unittest.TestCase):
    def test_every_test_file_can_be_read(self):
        folder = Path(__file__).resolve().parent.parent
        for path in [*folder.glob("tests/*.test"), *folder.glob("standin/*.test")]:
            self.assertTrue(script.parse(path.read_text(), path.name).steps)

    def test_a_mistake_names_its_line(self):
        for line in ("expct \"x\"", "press Banana", "expect Notes", 'type "é"'):
            with self.assertRaisesRegex(script.ScriptError, "line 3"):
                script.parse(f"Test: x\nrestart Headland\n{line}")

    def test_limits(self):
        steps = script.parse('Test: x\nrestart Headland\nexpect "A" within 250 milliseconds\n'
                             'expect interrupted "B" within 2 seconds').steps
        self.assertEqual([s.limit for s in steps], [None, 0.25, 2.0])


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

    def test_names_in_the_trace(self):
        self.assertEqual(keyboard.traced_name("Caps Lock+Tab"), "capslock+tab")


class Whole(unittest.TestCase):
    """A whole run with everything but the judgement replaced."""

    def test_a_test_that_stops_early_never_passes(self):
        made = runner.Runner(None, None, {"HEADLAND_KVM_AUDIO": "", "HEADLAND_KVM_VIDEO": ""})
        made.target = mock.Mock(restart_shell=lambda: 1.0)
        made._pace = lambda *_: False
        made._judge = lambda *_: None
        test = script.parse('Test: x\nrestart Headland\nexpect "A"\npress Down\nexpect "B"')
        with mock.patch.multiple(runner, Clock=mock.Mock(), Trace=mock.Mock(return_value=mock.Mock(raw=b""))), \
                mock.patch.multiple(runner.capture, Recorder=mock.Mock(), screenshot=mock.Mock()), \
                mock.patch.object(runner.time, "sleep"):
            result = made.run(test, lambda name: mock.Mock())
        self.assertEqual(len(result.failures), 1)
        self.assertIn("line 4: never reached", result.failures[0])


if __name__ == "__main__":
    unittest.main()
