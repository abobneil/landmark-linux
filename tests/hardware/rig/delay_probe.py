"""Runs on the laptop, sent there through ssh by delay.py. Needs the sound device for itself.

Plays clicks and prints the moment each one leaves the sound card, and prints the moment the
kernel receives each Right Shift. All times are on CLOCK_MONOTONIC.
"""
import ctypes
import fcntl
import glob
import json
import os
import select
import struct
import sys
import threading
import time

RATE, CLICKS, RIGHT_SHIFT, EVIOCSCLOCKID = 48000, 30, 54, 0x400445A0
lock = threading.Lock()


def say(**event):
    with lock:
        print(json.dumps(event), flush=True)


def watch_keys():
    devices = [open(path, "rb", buffering=0) for path in glob.glob("/dev/input/event*")]
    for device in devices:
        fcntl.ioctl(device, EVIOCSCLOCKID, struct.pack("i", time.CLOCK_MONOTONIC))
    while True:
        for device in select.select(devices, [], [])[0]:
            for seconds, micros, kind, code, value in struct.iter_unpack("llHHi", device.read(24 * 16)):
                if (kind, code, value) == (1, RIGHT_SHIFT, 1):
                    say(key=seconds + micros / 1e6)


def play_clicks(name):
    alsa = ctypes.CDLL("libasound.so.2")
    alsa.snd_pcm_writei.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_ulong]
    alsa.snd_pcm_writei.restype = ctypes.c_long
    alsa.snd_pcm_delay.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_long)]
    pcm, queued = ctypes.c_void_p(), ctypes.c_long()
    if alsa.snd_pcm_open(ctypes.byref(pcm), name.encode(), 0, 0) < 0:
        sys.exit("cannot open the sound device")
    # 16-bit, interleaved, two channels at the rate of HDMI, so that nothing is converted
    if alsa.snd_pcm_set_params(pcm, 2, 3, 2, RATE, 0, 40000) < 0:
        sys.exit("the sound device refuses the format")
    block = RATE // 100
    silence = bytes(block * 4)
    click = struct.pack("<hh", 16000, 16000) * 48 + bytes((block - 48) * 4)
    for count in range(100 + CLICKS * 23):  # one second of silence first, then a click every 230 ms
        clicking = count >= 100 and count % 23 == 0
        if alsa.snd_pcm_writei(pcm, click if clicking else silence, block) != block:
            sys.exit("the sound was interrupted")
        if clicking:
            alsa.snd_pcm_delay(pcm, ctypes.byref(queued))
            # The block just written is the last in the queue, and the click is at its beginning.
            say(click=time.monotonic() + (queued.value - block) / RATE)


threading.Thread(target=watch_keys, daemon=True).start()
say(ready=os.getpid())
play_clicks(sys.argv[1])
time.sleep(0.2)
sys.stdout.flush()
os._exit(0)
