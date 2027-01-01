"""The proof of sound: is this recording those words, whole, at the right speed and undamaged?

eSpeak NG gives the same samples for the same text and settings, and HDMI carries them without
change, so the recording is compared with the reference wave itself, piece by piece. That is much
stricter than speech recognition and needs no model.
"""
import array
import functools
import math
from dataclasses import dataclass

RATE = 8000              # speech is compared at this rate: enough for every vowel, cheap to compute
PIECE = RATE // 10       # 100 ms
TICK = RATE // 100       # 10 ms
HOLE = RATE // 200       # 5 ms: the steps in which a dropout is looked for
AUDIBLE = 60             # of 32768. An idle HDMI link records as 2 or less
TOO_QUIET = 1000         # a peak below this cannot be heard at a normal volume
ALIKE = 0.90             # correlation from which a piece counts as the same sound. Through the KVM the
                         # right words gave 0.96 or more; one wrong digit still failed at a limit of 0.5
LOCATE = RATE // 4        # how much of the reference is used to find where the speech begins
DRIFT = 4                # samples a piece may move against the one before: 0.5% too fast or slow.
                         # ALSA's rate conversion alone can be 0.2% off, which nobody can hear


@functools.cache
def _filters(source, target, shift):
    """Low-pass filters for changing the sample rate, one for each position between two samples."""
    common = math.gcd(source, target)
    phases, step = target // common, source // common
    width = source / target
    half = int(12 * width)
    filters = []
    for phase in range(phases):
        offset = (phase * step % phases) / phases + shift * width
        taps = []
        for n in range(-half, half + 1):
            x = (n - offset) / width * 0.9
            window = 0.5 + 0.5 * math.cos(math.pi * (n - offset) / (half + 1))
            taps.append((math.sin(math.pi * x) / (math.pi * x) if x else 1.0) * window)
        total = sum(taps)
        filters.append([t / total for t in taps])
    return filters, half


def resample(samples, source, target=RATE, shift=0.0):
    """Change the sample rate. `shift` moves the result by a part of a new sample."""
    filters, half = _filters(source, target, shift)
    padded = [0.0] * half + [float(s) for s in samples] + [0.0] * (half + 1)
    phases = len(filters)
    return [math.sumprod(padded[n * source // target:n * source // target + 2 * half + 1], filters[n % phases])
            for n in range(len(samples) * target // source)]


def mono(data):
    """16-bit stereo data -> one list, for the comparison."""
    both = array.array("h", data)
    return [(a + b) / 2 for a, b in zip(both[::2], both[1::2])]


def correlation(a, b):
    scale = math.sqrt(math.sumprod(a, a) * math.sumprod(b, b))
    return math.sumprod(a, b) / scale if scale else 0.0


def peaks(samples, size=TICK):
    return [max(map(abs, samples[i:i + size])) for i in range(0, len(samples) - size + 1, size)]


@dataclass
class Match:
    problem: str = ""        # empty when the sound is right
    start: int = 0           # first and last audible sample of the words, at RATE
    end: int = 0
    likeness: float = 0.0    # correlation with the reference, in the piece that fits worst
    speed: float = 0.0       # how much slower than the reference it played: 0.002 is 0.2%


def best_lag(heard, wanted, lags):
    size = len(wanted)
    energy = math.sumprod(wanted, wanted)
    best = (0.0, None)
    for lag in lags:
        if lag < 0 or lag + size > len(heard):
            continue
        part = heard[lag:lag + size]
        product = math.sumprod(part, wanted)
        if product > 0:
            own = math.sumprod(part, part)
            score = product / math.sqrt(energy * own) if own else 0.0
            if score > best[0]:
                best = (score, lag)
    return best


def compare(heard, source, rate, earliest, latest, over=None, stopped=None):
    """Look for the speech `source` in `heard`, beginning between the samples `earliest` and `latest`.

    `source` has `rate` samples a second. By the sample `over` the speech should have ended. With `stopped`, the speech was interrupted at about
    that sample of `heard`: only what came before counts.
    """
    reference = resample(source, rate)
    loud = max(map(abs, reference))
    audible = [i for i, s in enumerate(reference) if abs(s) > loud / 100]
    first, last = audible[0], audible[-1]
    length = last + 1 - first
    span = length if stopped is None else max(0, min(length, stopped - earliest))
    # The first tenth can still hold the end of speech that this one interrupted.
    window = heard[max(0, earliest) + PIECE:latest + span if over is None else over]
    if not window or max(map(abs, window)) < AUDIBLE:
        return Match("silence: nothing was heard")
    if max(map(abs, window)) < TOO_QUIET:
        return Match("the speech is far too quiet")
    score, start = best_lag(heard, reference[first:first + min(LOCATE, span)], range(max(0, earliest), latest + 1))
    if score < 0.5:
        return Match("there is sound, but it is not these words in this voice and speed", likeness=score)

    # First follow the speech loosely to learn how fast it really played, then compare it strictly
    # with a reference of that speed: in a hiss, half a sample of difference already matters.
    speed = _speed(heard, reference[first:last + 1], start)
    adjusted = round(rate / (1 + speed) / 10) * 10 if speed else rate
    versions = [resample(source, adjusted, shift=quarter / 4) for quarter in range(4)]
    scale = len(versions[0]) / len(reference)
    first, last = int(first * scale), min(int(last * scale), len(versions[0]) - 1)
    match = _follow(heard, [v[first:last + 1] for v in versions], start, loud, stopped)
    match.speed = speed
    return match


def _speed(heard, reference, start):
    trail, position = [], start
    for at in range(0, len(reference) - PIECE, PIECE):
        reach = 2 * DRIFT if not trail else DRIFT * (1 + (at - trail[-1][0]) // PIECE)
        score, found = best_lag(heard, reference[at:at + PIECE], range(position + at - reach, position + at + reach + 1))
        if score >= 0.9:
            position = found - at
            trail.append((at, position))
    if len(trail) < 2 or trail[-1][0] - trail[0][0] < RATE // 2:
        return 0.0
    return (trail[-1][1] - trail[0][1]) / (trail[-1][0] - trail[0][0])


def _follow(heard, versions, start, loud, stopped):
    """`versions` is the reference, and the same moved by one, two and three quarters of a sample."""
    exact = versions[0]
    scores, position = [], start
    for at in range(0, len(exact) - TICK + 1, PIECE):
        piece = exact[at:at + PIECE]
        here = at / RATE
        if stopped is not None and position + at + len(piece) > stopped:
            break
        part = heard[position + at:position + at + len(piece)]
        if max(map(abs, piece)) < loud / 20:  # a pause between words
            if part and max(map(abs, part)) > loud / 4:
                return Match(f"there is sound in the pause {here:.1f} seconds into the speech", start)
            continue
        near = range(position + at - DRIFT, position + at + DRIFT + 1)
        score, found = max((best_lag(heard, v[at:at + PIECE], near) for v in versions), key=lambda pair: pair[0])
        if score < ALIKE:
            if not part or max(map(abs, part)) < loud / 50:
                return Match(f"the speech drops out {here:.1f} seconds in", start, likeness=score)
            for want, got in zip(peaks(piece, HOLE), peaks(part, HOLE)):
                if want > loud / 8 and got < want / 10:
                    return Match(f"the speech drops out for a moment {here:.1f} seconds in", start, likeness=score)
            # A stall shifts everything after it, so look for the piece a little earlier and later.
            moved, later = best_lag(heard, piece, range(position + at - RATE // 10, position + at + RATE // 2))
            if moved >= ALIKE:
                return Match(f"the speech stalls or skips for {abs(later - at - position) * 1000 // RATE} ms, "
                             f"{here:.1f} seconds in", start, likeness=score)
            return Match(f"the sound stops matching the words {here:.1f} seconds in", start, likeness=score)
        position = found - at
        scores.append(score)
        gain = math.sumprod(heard[found:found + len(piece)], piece) / math.sumprod(piece, piece)
        for want, got in zip(peaks(piece, HOLE), peaks(heard[found:found + len(piece)], HOLE)):
            if want > loud / 8 and got < want * gain / 10:
                return Match(f"the speech drops out for a moment {here:.1f} seconds in", start, likeness=score)
    end = position + len(exact) if stopped is None else stopped
    return Match("", start, end, min(scores, default=0.0))


def clipped(data):
    """How many samples sit at full scale next to another one that does: a flattened wave."""
    worst = 0
    both = array.array("h", data)
    for channel in (both[::2], both[1::2]):
        flat = [abs(s) >= 32700 for s in channel]
        worst = max(worst, sum(a and b for a, b in zip(flat, flat[1:])))
    return worst


def sounds(samples, shortest=RATE // 50, join=RATE // 10):
    """Every stretch of sound as (start, end), with gaps shorter than `join` closed."""
    found = []
    for i, peak in enumerate(peaks(samples)):
        if peak >= AUDIBLE:
            if found and i * TICK - found[-1][1] < join:
                found[-1][1] = (i + 1) * TICK
            else:
                found.append([i * TICK, (i + 1) * TICK])
    return [(a, b) for a, b in found if b - a >= shortest]
