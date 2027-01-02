"""The proof of sound: is this recording those words, whole, at the right speed and undamaged?

The recording is compared with the same words from the same eSpeak NG. Their waves differ:
inside a running shell the engine carries its state from one utterance to the next, so the
hiss and the exact moment of each vocal pulse change. What stays is the loudness in each
band of pitch from moment to moment, which is also what an ear goes by. So that is compared,
in decibels, a tenth of a second at a time.
"""
import array
import functools
import math
from dataclasses import dataclass

RATE = 8000              # speech is compared at this rate: enough to tell all words apart
HOP = RATE // 200        # 5 ms, the step in which the loudness is followed
WINDOW = RATE // 40      # 25 ms, the stretch each step looks at
BANDS = 22               # of 160 Hz each, from 120 Hz to 3.6 kHz
DEPTH = 40               # dB below the loudest moment: what is quieter counts as silence
PIECE = 20               # steps in a piece: 100 ms
SLACK = RATE * 12 // 1000  # how far a pause may sit from where the reference has it
AUDIBLE = 60             # of 32768. An idle HDMI link records as 2 or less
TOO_QUIET = 1000         # a peak below this cannot be heard at a normal volume
# Measured on the real shell, in dB: the right words differ by about 1, and at most 2.6 in the worst
# piece. Words that differ in one digit reach 10 or more where they differ.
PIECE_LIMIT = 6.5
MEAN_LIMIT = 3.0
SPEED_LIMIT = 0.015      # ALSA's rate conversion alone plays 0.2 to 0.5% slow, which nobody can hear


@functools.cache
def _filters(source, target):
    """Low-pass filters for changing the sample rate, one for each position between two samples."""
    common = math.gcd(source, target)
    phases, step = target // common, source // common
    width = source / target
    half = int(12 * width)
    filters = []
    for phase in range(phases):
        offset = (phase * step % phases) / phases
        taps = []
        for n in range(-half, half + 1):
            x = (n - offset) / width * 0.9
            window = 0.5 + 0.5 * math.cos(math.pi * (n - offset) / (half + 1))
            taps.append((math.sin(math.pi * x) / (math.pi * x) if x else 1.0) * window)
        total = sum(taps)
        filters.append([t / total for t in taps])
    return filters, half


def resample(samples, source, target=RATE):
    filters, half = _filters(source, target)
    padded = [0.0] * half + [float(s) for s in samples] + [0.0] * (half + 1)
    phases = len(filters)
    return [math.sumprod(padded[n * source // target:n * source // target + 2 * half + 1], filters[n % phases])
            for n in range(len(samples) * target // source)]


def mono(data):
    """16-bit stereo data -> one list, for the comparison."""
    both = array.array("h", data)
    return [(a + b) / 2 for a, b in zip(both[::2], both[1::2])]


def peaks(samples, size=RATE // 100):
    return [max(map(abs, samples[i:i + size])) for i in range(0, len(samples) - size + 1, size)]


@functools.cache
def _waves():
    hann = [0.5 - 0.5 * math.cos(2 * math.pi * (n + 0.5) / WINDOW) for n in range(WINDOW)]
    return [[[h * wave(2 * math.pi * k * n / WINDOW) for n, h in enumerate(hann)] for wave in (math.cos, math.sin)]
            for k in range(3, 3 + 4 * BANDS)]


def loudness(samples):
    """The energy in each band, for every step. Step n is centred on the sample n * HOP."""
    half = WINDOW // 2
    padded = [0.0] * half + samples + [0.0] * half
    steps = []
    for at in range(0, len(samples), HOP):
        part = padded[at:at + WINDOW]
        lines = [math.sumprod(part, c) ** 2 + math.sumprod(part, s) ** 2 for c, s in _waves()]
        steps.append([sum(lines[i:i + 4]) for i in range(0, 4 * BANDS, 4)])
    return steps


def _decibels(steps, loudest):
    """Relative to the loudest step, so that the volume does not matter."""
    floor = loudest * 10 ** (-DEPTH / 10)
    return [[10 * math.log10(max(band, floor) / loudest) for band in step] for step in steps]


@dataclass
class Match:
    problem: str = ""        # empty when the sound is right
    start: int = 0           # first and last audible sample of the words, at RATE
    end: int = 0
    onset: int = 0           # the first sample that is not silence; a soft sound is audible only later
    near: int = 0            # where the words begin by their bands, to about 10 ms, whatever came before
    alone: bool = True       # silence came before it, so that `start` and `onset` are exact
    difference: float = 0.0  # from the reference in dB, in the piece that fits worst
    speed: float = 0.0       # how much slower than the reference it played: 0.002 is 0.2%


@functools.lru_cache(maxsize=64)
def _trimmed(data, rate):
    """(the audible part, samples of soft sound before it, peak) of a reference, at RATE."""
    reference = resample(array.array("h", data), rate)
    loud = max(map(abs, reference))
    first = next(i for i, s in enumerate(reference) if abs(s) > loud / 100)
    last = len(reference) - next(i for i, s in enumerate(reversed(reference)) if abs(s) > loud / 100)
    sounding = next(i for i, s in enumerate(reference) if abs(s) > 32)
    return reference[first:last], first - sounding, loud


@functools.lru_cache(maxsize=64)
def _reference_loudness(data, rate):
    return loudness(_trimmed(data, rate)[0])


def compare(heard, data, rate, earliest, latest, over=None, stopped=None):
    """Look for the speech `data` in `heard`, beginning between the samples `earliest` and `latest`.

    `data` is 16-bit mono sound with `rate` samples a second. By the sample `over` the speech should have ended. With
    `stopped`, it was interrupted at about that sample of `heard`: only what came before counts.
    """
    reference, lead, loud = _trimmed(data, rate)

    earliest = max(0, earliest)
    end = (latest + len(reference) + RATE // 10) if stopped is None else stopped
    # The first tenth of a second can still hold the end of speech that this one interrupted.
    window = heard[earliest + RATE // 10:end if over is None else over]
    if not window or max(map(abs, window)) < AUDIBLE:
        return Match("silence: nothing was heard")
    if max(map(abs, window)) < TOO_QUIET:
        return Match("the speech is far too quiet")

    heard_steps = loudness(heard[earliest:end])
    if stopped is None:
        wanted_steps = _reference_loudness(data, rate)
    else:
        # The moment of the interruption is known only roughly, so leave out the last 50 ms.
        count = max(PIECE, (stopped - earliest) // HOP - 20)
        wanted_steps = loudness(reference[:count * HOP + WINDOW])[:count]
    wanted = _decibels(wanted_steps, max(map(sum, wanted_steps)) / BANDS)

    def follow(begin):
        """The differences of all pieces from there on, and how far the speech lagged at each."""
        near = heard_steps[begin:begin + len(wanted) + PIECE]
        got = _decibels(near, max(max(map(sum, near)) / BANDS, 1e-9))
        silent = [-float(DEPTH)] * BANDS

        def difference(at, lag, steps):
            pairs = [(wanted[i], got[i + lag] if 0 <= i + lag < len(got) else silent)
                     for i in range(at, min(at + steps, len(wanted)))]
            return sum(abs(a - b) for x, y in pairs for a, b in zip(x, y)) / BANDS / len(pairs)

        lag, reach, found = 0, 1, []
        for at in range(0, max(1, len(wanted) - PIECE // 2), PIECE):
            if max(max(step) for step in wanted[at:at + PIECE]) < -25:  # a pause: no place to hold on to
                found.append((difference(at, lag, PIECE), lag))
                reach += 1
                continue
            score, _, lag = min((difference(at, lag + move, PIECE), abs(move), lag + move)
                                for move in range(-reach, reach + 1))
            found.append((score, lag))
            reach = 1
        return found

    # Find the beginning by its first 0.3 seconds.
    opening = wanted[:60]
    level = max(max(map(sum, heard_steps)) / BANDS, 1e-9)
    levels = _decibels(heard_steps, level)
    begin = min(range(0, max(1, min((latest - earliest) // HOP, len(levels) - len(opening)))),
                key=lambda b: sum(abs(p - q) for x, y in zip(opening, levels[b:]) for p, q in zip(x, y)))
    found = follow(begin)
    scores = [score for score, _ in found]
    start = _onset(heard, earliest + begin * HOP, loud / 100)
    worst = max(scores)

    lags = [lag for _, lag in found]
    if sum(scores[:3]) / len(scores[:3]) > PIECE_LIMIT:
        return Match("there is sound, but it is not these words in this voice and speed", start, difference=worst)
    if worst > PIECE_LIMIT:
        piece = next(i for i, score in enumerate(scores) if score > PIECE_LIMIT)
        at = earliest + (begin + piece * PIECE + lags[piece]) * HOP
        silent = max(map(abs, heard[at + PIECE * HOP // 4:at + PIECE * HOP]), default=0) < max(map(abs, window)) / 50
        return Match(f"{'the speech drops out' if silent else 'the sound stops matching the words'} "
                     f"{piece / 10:.1f} seconds in", start, difference=worst)
    hole = _dropout(heard, reference[:len(wanted) * HOP], earliest + begin * HOP, lags)
    if hole is not None:
        return Match(f"the speech drops out for a moment {hole / RATE:.1f} seconds in", start, difference=worst)
    if sum(scores) / len(scores) > MEAN_LIMIT:
        return Match("the sound is only roughly like these words", start, difference=worst)
    lag = found[-1][1]
    speed = lag / len(wanted)
    if abs(speed) > SPEED_LIMIT + 2 / len(wanted):  # a short text cannot be measured as closely
        return Match(f"the speech plays {abs(speed) * 100:.0f}% too {'slow' if speed > 0 else 'fast'}", start,
                     difference=worst, speed=speed)
    length = len(reference) + lag * HOP if stopped is None else stopped - start
    before = heard[max(0, start - RATE // 50):start - RATE // 200]
    alone = max(map(abs, before), default=0) < AUDIBLE
    return Match("", start, start + length, start - lead, earliest + begin * HOP, alone, worst, speed)


def _onset(heard, near, threshold):
    """The exact sample at which the speech becomes audible, close to where its bands say it does."""
    threshold = max(threshold, AUDIBLE)
    for i in range(max(0, near - RATE * 15 // 1000), min(len(heard), near + RATE * 25 // 1000)):
        if abs(heard[i]) > threshold:
            return i
    return near


def _silences(samples, level, shortest):
    """Every unbroken stretch of at least `shortest` samples that stays below `level`, as (start, end)."""
    found, begun = [], 0
    for i, sample in enumerate(samples):
        if abs(sample) >= level:
            if i - begun >= shortest:
                found.append((begun, i))
            begun = i + 1
    return found


def _dropout(heard, reference, start, lags):
    """Where the recording goes silent for a moment and the reference does not.

    Speech crosses zero all the time but never stays there, except in its own short pauses.
    """
    part = heard[start:start + len(reference) + max(lags) * HOP]
    loud = max(map(abs, reference))
    gain = max(map(abs, part), default=0) / loud
    pauses = _silences(reference + [loud], loud / 50, RATE * 4 // 1000)
    for begun, ended in _silences(part, loud * gain / 100, RATE * 7 // 1000):
        lag = lags[min(begun // (PIECE * HOP), len(lags) - 1)] * HOP
        begun, ended = begun - lag, ended - lag
        # Pauses may sit a few milliseconds elsewhere than in the reference.
        natural = sum(max(0, min(ended, b + SLACK) - max(begun, a - SLACK)) for a, b in pauses)
        around = reference[max(0, begun - 5 * SLACK):ended + 5 * SLACK]
        unexplained = ended - begun - natural * 1.15  # the longer the pause, the more it can differ
        if unexplained >= RATE * 7 // 1000 and RATE // 50 < begun < ended < len(reference) - 5 * SLACK \
                and max(map(abs, around), default=0) > loud / 8:
            return max(begun, 0)
    return None


def after(data, rate, seconds):
    """What is left of the 16-bit sound `data` so long after its first audible sample."""
    samples = array.array("h", data)
    loud = max(map(abs, samples))
    first = next(i for i, s in enumerate(samples) if abs(s) > loud / 100)
    return samples[first + int(seconds * rate):].tobytes()


def loud_moment(data, rate, after):
    """The first moment, in seconds from the first sound, from `after` on in which the speech is loud
    for 120 ms. Interrupting it in a pause would prove nothing."""
    reference = resample(array.array("h", data), rate)
    first = next(i for i, s in enumerate(reference) if abs(s) > 32)
    levels = peaks(reference[first:])
    for i in range(int(after * 100), len(levels) - 12):
        if min(levels[i:i + 12]) > max(levels) / 8:
            return (i + 4) / 100
    return after


def clipped(data):
    """How many samples sit at full scale next to another one that does: a flattened wave."""
    worst = 0
    both = array.array("h", data)
    for channel in (both[::2], both[1::2]):
        flat = [abs(s) >= 32700 for s in channel]
        worst = max(worst, sum(a and b for a, b in zip(flat, flat[1:])))
    return worst


TEN_MS = RATE // 100


def sounds(samples, shortest=RATE // 50, join=RATE // 10):
    """Every stretch of sound as (start, end), with gaps shorter than `join` closed."""
    found = []
    for i, peak in enumerate(peaks(samples)):
        if peak >= AUDIBLE:
            if found and i * TEN_MS - found[-1][1] < join:
                found[-1][1] = (i + 1) * TEN_MS
            else:
                found.append([i * TEN_MS, (i + 1) * TEN_MS])
    return [(a, b) for a, b in found if b - a >= shortest]
