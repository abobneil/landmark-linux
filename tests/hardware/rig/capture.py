"""What the KVM sees and hears: the laptop's screen and sound, as they leave its HDMI port."""
import array
import subprocess
import threading
import time
import wave

from . import RigError

RATE = 48000
FRAME = 4  # bytes: two channels of 16 bits
WARM_UP = 0.3  # the device clicks when it opens; nothing in this time counts


def screenshot(device, path):
    for _ in range(3):
        command = ["ffmpeg", "-nostdin", "-loglevel", "error", "-f", "v4l2", "-input_format", "mjpeg",
                   "-video_size", "1920x1080", "-framerate", "30", "-i", device,
                   "-vf", r"select=gte(n\,8)", "-frames:v", "1", "-y", str(path)]
        try:
            if subprocess.run(command, capture_output=True, timeout=10).returncode == 0:
                return True
        except subprocess.TimeoutExpired:
            pass
        time.sleep(1)
    return False


class Recorder:
    """Records until stopped, and knows when each sample was heard on this computer's clock.

    A block of samples arrives some time after its last sample was heard, never before. The
    smallest delay seen near a moment therefore gives the time of the samples around it.
    """

    def __init__(self, device):
        self.command = ["ffmpeg", "-nostdin", "-loglevel", "error", "-f", "alsa", "-ar", str(RATE), "-ac", "2",
                        "-i", device, "-f", "s16le", "-flush_packets", "1", "-"]
        self.data = bytearray()
        self.arrivals = []  # (number of frames so far, time.monotonic())
        self.stopping = False
        self.process = None
        self.thread = threading.Thread(target=self._read, daemon=True)
        self.thread.start()
        deadline = time.monotonic() + 8
        while len(self.data) < RATE * FRAME * (WARM_UP + 0.1):
            if time.monotonic() > deadline:
                self.stop()
                raise RigError("no sound data arrives from the KVM")
            time.sleep(0.02)

    def _read(self):
        # The sound device can vanish for a moment while the laptop restarts; open it again then.
        while not self.stopping:
            self.process = subprocess.Popen(self.command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
            while block := self.process.stdout.read1(65536):
                now = time.monotonic()
                self.data += block
                self.arrivals.append((len(self.data) // FRAME, now))
            self.process.wait()
            if not self.stopping:
                time.sleep(0.2)

    def first_sound(self, since, level):
        """When the first sound after the moment `since` was heard, or None. For use while recording."""
        arrivals = list(self.arrivals)
        so_far = Recording(bytes(self.data), arrivals)
        first = so_far.sample_at(since)
        samples = array.array("h", so_far.data[first * FRAME:arrivals[-1][0] * FRAME])
        if max(samples, default=0) < level:
            return None
        return so_far.time_of(first + next(i for i, s in enumerate(samples) if s >= level) // 2)

    def stop(self):
        self.stopping = True
        if self.process:
            self.process.terminate()
        self.thread.join(timeout=3)
        return Recording(bytes(self.data[:len(self.data) // FRAME * FRAME]), self.arrivals)


class Recording:
    def __init__(self, data, arrivals):
        self.data = data
        # One anchor for each second: the time of sample 0, as the blocks near that second tell it.
        anchors = {}
        for count, arrived in arrivals:
            second = count // RATE
            start = arrived - count / RATE
            anchors[second] = min(anchors.get(second, start), start)
        self.anchors = sorted(anchors.items())

    def _anchor(self, second):
        near = [start for s, start in self.anchors if abs(s - second) <= 2]
        return min(near) if near else self.anchors[-1][1]

    def time_of(self, sample):
        return self._anchor(sample // RATE) + sample / RATE

    def sample_at(self, moment):
        sample = int((moment - self.anchors[0][1]) * RATE)
        sample = int((moment - self._anchor(max(sample, 0) // RATE)) * RATE)
        return max(0, min(sample, len(self.data) // FRAME))

    def gap(self, since=0):
        """The longest stretch the recorder missed after the moment `since`, in seconds."""
        starts = [start for second, start in self.anchors if start + second + 1 > since]
        return max((b - a for a, b in zip(starts, starts[1:])), default=0)

    def save(self, path):
        with wave.open(str(path), "wb") as out:
            out.setnchannels(2)
            out.setsampwidth(2)
            out.setframerate(RATE)
            out.writeframes(self.data)
