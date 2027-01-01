"""The KVM's keyboard: a CH9329 chip on a serial port that is a real USB keyboard to the laptop.

US layout. The chip also sends status frames nobody asked for, mostly while the laptop
restarts, so a reply is found by its command code and never by its position.
"""
import time

from . import RigError

MODIFIERS = {"ctrl": 1, "shift": 2, "alt": 4, "super": 8, "right ctrl": 16, "right shift": 32, "right alt": 64}
KEYS = {
    "enter": 0x28, "escape": 0x29, "backspace": 0x2A, "tab": 0x2B, "space": 0x2C, "caps lock": 0x39,
    "insert": 0x49, "home": 0x4A, "page up": 0x4B, "delete": 0x4C, "end": 0x4D, "page down": 0x4E,
    "right": 0x4F, "left": 0x50, "down": 0x51, "up": 0x52,
    **{f"f{i}": 0x39 + i for i in range(1, 13)},
    **{f"numpad {d}": 0x59 + i for i, d in enumerate("1234567890")},
}
CHARACTERS = {" ": (0, 0x2C)}  # character -> (modifier, key)
for i in range(26):
    CHARACTERS[chr(97 + i)] = (0, 4 + i)
    CHARACTERS[chr(65 + i)] = (2, 4 + i)
for plain, shifted, code in zip("1234567890-=[]\\;'`,./", "!@#$%^&*()_+{}|:\"~<>?",
                                [*range(0x1E, 0x28), 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38]):
    CHARACTERS[plain] = (0, code)
    CHARACTERS[shifted] = (2, code)

GET_INFO, SEND_KEYS = 0x01, 0x02


def parse_combination(text):
    """'Insert+Control+Up' -> [(modifier bit, key code)], one of the two each, in the order written."""
    keys = []
    for part in text.split("+"):
        name = " ".join(part.lower().split())
        name = {"capslock": "caps lock", "control": "ctrl"}.get(name, name)
        if name in MODIFIERS:
            keys.append((MODIFIERS[name], 0))
        elif name in KEYS:
            keys.append((0, KEYS[name]))
        elif name in CHARACTERS:
            keys.append((0, CHARACTERS[name][1]))
        else:
            raise ValueError(f"there is no key called {part.strip()!r}")
    return keys


def traced_names(text):
    """What the shell's trace says while a combination is pressed: 'Insert+Tab' -> insert, insert+tab."""
    names = ["".join(part.lower().split()) for part in text.split("+")]
    names = ["control" if name == "ctrl" else name for name in names]
    return ["+".join(names[:count]) for count in range(1, len(names) + 1)]


def frame(command, data=b""):
    body = bytes([0x57, 0xAB, 0, command, len(data)]) + bytes(data)
    return body + bytes([sum(body) & 255])


class Keyboard:
    def __init__(self, path):
        import serial  # here, so that everything except the real hardware works without pyserial
        try:
            self.port = serial.Serial(path, 57600, timeout=0.5, exclusive=True)
        except serial.SerialException as error:
            raise RigError(f"cannot open the KVM's keyboard: {error}")
        self.port.write(bytes(16))  # ends a frame that an interrupted program left half sent
        self.port.flush()
        time.sleep(0.05)
        self.port.reset_input_buffer()

    def close(self):
        try:
            self._report(0, [])
        except (RigError, OSError):  # it does not answer, or is gone
            pass
        self.port.close()

    def _command(self, command, data=b"", tries=3):
        for _ in range(tries):
            self.port.write(frame(command, data))
            deadline = time.monotonic() + 0.5
            while time.monotonic() < deadline:
                reply = self._read_frame()
                if reply is None:
                    break
                if reply[0] == command | 0x80:
                    return reply[1]
                if reply[0] == command | 0xC0:  # the chip reports an error
                    break
            self.port.reset_input_buffer()
        raise RigError("the KVM's keyboard does not answer")

    def _read_frame(self):
        """The next well-formed frame as (command, data), or None when nothing more comes."""
        window = b""
        while window[-2:] != b"\x57\xab":
            byte = self.port.read(1)
            if not byte:
                return None
            window += byte
        head = self.port.read(3)
        if len(head) < 3:
            return None
        rest = self.port.read(head[2] + 1)
        if len(rest) < head[2] + 1:
            return None
        return head[1], rest[:-1]

    def _report(self, modifiers, codes):
        self._command(SEND_KEYS, bytes([modifiers, 0, *codes, *[0] * (6 - len(codes))]))

    def connected(self):
        try:
            return self._command(GET_INFO, tries=1)[1] == 1
        except RigError:
            return False

    def press(self, combination, hold=0.03):
        """Press and release. Returns when (time.monotonic) the first and the last key was sent."""
        began = time.monotonic()
        modifiers, down = 0, []
        # One key after the other, as a hand does it: Insert is down before Tab is.
        for modifier, code in parse_combination(combination):
            modifiers |= modifier
            if code:
                down.append(code)
            sent = time.monotonic()
            self._report(modifiers, down)
            time.sleep(0.01)
        time.sleep(hold)
        self._report(0, [])
        return began, sent

    def type(self, text):
        began = time.monotonic()
        for character in text:
            modifier, code = CHARACTERS[character]
            sent = time.monotonic()
            self._report(modifier, [code])
            time.sleep(0.02)
            self._report(0, [])
            time.sleep(0.02)
        return began, sent
