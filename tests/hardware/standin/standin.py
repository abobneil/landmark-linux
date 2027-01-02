#!/usr/bin/env python3
"""A stand-in for Headland's shell, to prove that the rig catches mistakes.

It keeps to the same contract: reads the keyboard, writes the speech trace, speaks with eSpeak NG.
The file named in STANDIN_FAULT can hold the name of one mistake to make,
almost always with the Settings item.
"""
import array
import ctypes
import glob
import json
import math
import os
import selectors
import struct
import threading
import time

ITEMS = ["Notes", "Settings", "Help", "Shut down"]
KEY_NAMES = {103: "up", 108: "down", 102: "home", 107: "end", 15: "tab", 110: "insert",
             58: "capslock", 29: "control"}
RATE = 22050
alsa = ctypes.CDLL("libasound.so.2")
alsa.snd_pcm_writei.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_ulong]
alsa.snd_pcm_writei.restype = ctypes.c_long
for name in ("prepare", "drop", "start"):
    getattr(alsa, f"snd_pcm_{name}").argtypes = [ctypes.c_void_p]
alsa.snd_pcm_delay.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_long)]


def fault():
    try:
        return open(os.environ["STANDIN_FAULT"]).read().strip()
    except (KeyError, OSError):
        return ""


class Trace:
    def __init__(self):
        path = os.environ["HEADLAND_SPEECH_TRACE"]
        os.makedirs(os.path.dirname(path), exist_ok=True)
        self.seq = self.last_id = 0
        if os.path.exists(path):  # after a restart the numbers carry on
            for line in open(path):
                try:
                    event = json.loads(line)
                except ValueError:
                    continue
                self.seq, self.last_id = max(self.seq, event["seq"]), max(self.last_id, event.get("id", 0))
        self.file = open(path, "a", buffering=1, opener=lambda p, flags: os.open(p, flags, 0o600))
        self.lock = threading.Lock()

    def write(self, **event):
        with self.lock:
            self.seq += 1
            self.file.write(json.dumps({"seq": self.seq, "t_ms": time.monotonic_ns() // 1_000_000, **event}) + "\n")


class Sound:
    def __init__(self):
        self.pcm = ctypes.c_void_p()
        device = os.environ.get("HEADLAND_AUDIO_DEVICE", "default").encode()
        while alsa.snd_pcm_open(ctypes.byref(self.pcm), device, 0, 0) < 0:
            time.sleep(0.05)  # early in the startup the sound card may not be there yet
        # 16-bit little endian, interleaved, one channel, 40 ms of buffer
        if alsa.snd_pcm_set_params(self.pcm, 2, 3, 1, RATE, 1, 40000) < 0:
            raise SystemExit("the sound device refuses the format")

    def play(self, data, cancelled):
        """Returns True when everything was heard, False when cancelled."""
        alsa.snd_pcm_prepare(self.pcm)
        chunk = RATE // 100 * 2
        for i in range(0, len(data), chunk):
            if cancelled.is_set():
                alsa.snd_pcm_drop(self.pcm)
                return False
            block = data[i:i + chunk]
            if alsa.snd_pcm_writei(self.pcm, block, len(block) // 2) < 0:
                alsa.snd_pcm_prepare(self.pcm)
        alsa.snd_pcm_start(self.pcm)  # short sounds may not have filled the buffer
        left = ctypes.c_long()
        while alsa.snd_pcm_delay(self.pcm, ctypes.byref(left)) == 0 and left.value > 0:
            if cancelled.is_set():
                alsa.snd_pcm_drop(self.pcm)
                return False
            time.sleep(0.005)
        alsa.snd_pcm_drop(self.pcm)
        return True


class Voice:
    """eSpeak NG inside this process, as the shell uses it: its state runs on between utterances,
    so the same words never give quite the same samples twice."""

    def __init__(self):
        self.lib = ctypes.CDLL("libespeak-ng.so.1")
        self.lib.espeak_Initialize(2, 10, None, 0)  # samples go to the callback, 10 ms at a time
        callback = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(ctypes.c_short), ctypes.c_int, ctypes.c_void_p)
        self.taken = []
        self.callback = callback(self.take)  # kept, or it would be freed while the library uses it
        self.lib.espeak_SetSynthCallback(self.callback)
        self.lib.espeak_SetVoiceByName(b"en-us")
        self.lib.espeak_Synth.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_uint, ctypes.c_int,
                                          ctypes.c_uint, ctypes.c_uint, ctypes.c_void_p, ctypes.c_void_p]

    def take(self, samples, count, _events):
        if samples and count > 0:
            self.taken.append(ctypes.string_at(samples, count * 2))
        return 0

    def render(self, text, rate=175):
        self.taken.clear()
        data = text.encode()
        self.lib.espeak_SetParameter(1, rate, 0)
        self.lib.espeak_Synth(data, len(data) + 1, 0, 1, 0, 1, None, None)
        samples = array.array("h", b"".join(self.taken))
        first = next((i for i, s in enumerate(samples) if abs(s) > 32), 0)  # nobody should wait for silence
        return samples[first:].tobytes()


def tone(seconds, pitch=440, level=12000):
    return array.array("h", (int(level * math.sin(2 * math.pi * pitch * i / RATE))
                             for i in range(int(RATE * seconds)))).tobytes()


def spoil(mistake, text, data):
    """What is really played when the trace claims `text`."""
    samples = array.array("h", data)
    if mistake == "silence":
        return bytes(len(data))
    if mistake == "tone":
        return tone(len(samples) / RATE)
    if mistake == "wrong audio":
        return VOICE.render("Help, 3 of 4")
    if mistake == "similar audio":
        return VOICE.render("Settings, 3 of 4")
    if mistake == "wrong speed":
        return VOICE.render(text, 200)
    if mistake == "clipping":
        return array.array("h", (max(-32768, min(32767, s * 4)) for s in samples)).tobytes()
    if mistake == "dropout":
        loudest = max(range(len(samples)), key=lambda i: abs(samples[i]))
        samples[loudest:loudest + RATE // 50] = array.array("h", bytes(RATE // 50 * 2))
        return samples.tobytes()
    if mistake == "stall":
        middle = max(range(len(samples)), key=lambda i: abs(samples[i]))
        return samples[:middle].tobytes() + bytes(RATE // 20 * 2) + samples[middle:].tobytes()
    if mistake == "cut short":
        return samples[:len(samples) // 2].tobytes() + bytes(len(data) // 2)
    return data


class Speech:
    def __init__(self, trace):
        self.trace, self.sound, self.id = trace, Sound(), trace.last_id
        self.queue, self.wake = [], threading.Condition()
        self.cancelled = threading.Event()
        threading.Thread(target=self.work, daemon=True).start()

    def say(self, *texts, interrupt=True):
        mistake = fault()
        if texts and texts[0].startswith("Settings"):
            if mistake == "missing":
                texts = ()
            elif mistake == "wrong word":
                texts = (texts[0].replace("Settings", "Setting"),)
            elif mistake == "extra":
                texts = (*texts, "And one more thing")
        with self.wake:
            if interrupt:
                for waiting in self.queue:
                    self.trace.write(event="cancelled", **waiting)
                self.queue.clear()
                self.cancelled.set()
            for text in texts:
                self.id += 1
                self.queue.append({"id": self.id, "text": text})
                self.trace.write(event="queued", id=self.id, text=text)
            self.wake.notify()

    def work(self):
        while True:
            with self.wake:
                while not self.queue:
                    self.wake.wait()
                item = self.queue.pop(0)
                self.cancelled.clear()
            mistake = fault() if item["text"].startswith("Settings") else ""
            data = VOICE.render(item["text"])
            if fault() == "sluggish":
                time.sleep(0.045)
            if mistake == "slow":
                time.sleep(1.2)
            if mistake == "failed":
                self.trace.write(event="failed", **item)
                continue
            self.trace.write(event="started", **item)
            whole = self.sound.play(spoil(mistake, item["text"], data), self.cancelled)
            if not whole and fault() == "goes on":
                self.trace.write(event="cancelled", **item)
                self.sound.play(VOICE.render("Launcher. Notes, 1 of 4."), threading.Event())
                continue
            self.trace.write(event="finished" if whole else "cancelled", **item)
            if mistake == "untraced sound":
                self.sound.play(VOICE.render("Surprise"), threading.Event())


def keys():
    """Key names as they are pressed, on every keyboard, including one that is plugged in later."""
    selector, open_devices, checked, command = selectors.DefaultSelector(), {}, 0, ""
    while True:
        if time.monotonic() - checked > 1:
            checked = time.monotonic()
            for path in glob.glob("/dev/input/event*"):
                if path not in open_devices:
                    open_devices[path] = open(path, "rb", buffering=0)
                    selector.register(open_devices[path], selectors.EVENT_READ, path)
        for ready, _ in selector.select(1):
            try:
                data = ready.fileobj.read(24 * 16)
            except OSError:
                selector.unregister(ready.fileobj)
                del open_devices[ready.data]
                continue
            for _, _, kind, code, value in struct.iter_unpack("llHHi", data):
                if kind != 1 or value == 2 or code not in KEY_NAMES:
                    continue
                name = KEY_NAMES[code]
                if name in ("insert", "capslock"):
                    command = name + "+" if value else ""
                    if value:
                        yield name
                elif value:
                    yield command + name


def main():
    global VOICE
    trace = Trace()
    VOICE = Voice()
    speech = Speech(trace)
    if fault() != "no startup sound":
        speech.sound.play(tone(0.15, 660), threading.Event())
    speech.say("Headland. Launcher. Notes, 1 of 4.")
    at = 0
    for key in keys():
        trace.write(event="key", key=key)
        if key in ("insert+tab", "capslock+tab"):
            speech.say(f"Launcher. {ITEMS[at]}, {at + 1} of {len(ITEMS)}.")
            continue
        if key == "control":
            speech.say()
        if key not in ("up", "down", "home", "end"):
            continue
        new = {"up": at - 1, "down": at + 1, "home": 0, "end": len(ITEMS) - 1}[key]
        if 0 <= new < len(ITEMS):
            at = new
            speech.say(f"{ITEMS[at]}, {at + 1} of {len(ITEMS)}")
        else:
            speech.say("End of list" if new > 0 else "Start of list")


main()
