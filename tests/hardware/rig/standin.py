"""Puts the stand-in on the laptop for one run, and uses it to prove what the rig catches."""
import re

from . import RigError, script

PLACE = "/usr/local/lib/headland-standin"
UNIT = "headland-standin.service"
SETTINGS = {"HEADLAND_SERVICE": UNIT, "HEADLAND_TRACE": "/run/headland-standin/speech-trace.jsonl"}

# The mistake the stand-in makes -> what the rig has to say about it, and about nothing else.
MISTAKES = {
    "": None,
    "wrong word": r'wrong words: expected "Settings, 2 of 4", the shell said "Setting, 2 of 4"',
    "missing": r'missing: the shell never said "Settings, 2 of 4"',
    "extra": r'extra: the shell also said "And one more thing"',
    "silence": r'"Settings, 2 of 4": silence',
    "tone": r'"Settings, 2 of 4": there is sound, but it is not these words',
    "wrong audio": r'"Settings, 2 of 4": there is sound, but it is not these words',
    "similar audio": r'"Settings, 2 of 4": the sound stops matching the words|the speech drops out',
    "wrong speed": r'"Settings, 2 of 4": (the sound stops matching|there is sound, but it is not) ',
    "cut short": r'"Settings, 2 of 4": the speech drops out',
    "dropout": r'"Settings, 2 of 4": the speech drops out for a moment',
    "stall": r'"Settings, 2 of 4": the speech (stalls|drops out)',
    "untraced sound": r"a sound that nothing in the trace explains",
    "clipping": r'"Settings, 2 of 4": the sound is clipped',
    "slow": r'too slow: "Settings, 2 of 4" was heard after \d+ ms',
    # With a real restart, because the HDMI link coming up must not pass for the startup sound.
    "no startup sound": r"silence: no sound was heard here",
}
AT_STARTUP = {"no startup sound"}


def install(target, folder, audio, real):
    """The real shell, if there is one, steps aside and is brought back by remove()."""
    if target.run("command -v python3 espeak-ng || true").count(b"\n") < 2:
        raise RigError("the stand-in needs python3 and espeak-ng on the laptop")
    remove(target)
    target.root(f"""mkdir -p {PLACE}
        if systemctl is-enabled -q {real} 2>/dev/null; then echo {real} > {PLACE}/restore; fi
        systemctl disable --now {real} 2>/dev/null || true""")
    target.root(f"cat > {PLACE}/standin.py", data=(folder / "standin.py").read_bytes())
    unit = (folder / UNIT).read_text().replace("@AUDIO@", audio)
    target.root(f"cat > /etc/systemd/system/{UNIT}; systemctl daemon-reload; systemctl enable {UNIT}",
                data=unit.encode())


def remove(target):
    target.root(f"""systemctl disable --now {UNIT} 2>/dev/null
        real=$(cat {PLACE}/restore 2>/dev/null)
        rm -rf {PLACE} /etc/systemd/system/{UNIT} /run/headland-standin
        systemctl daemon-reload; systemctl reset-failed {UNIT} 2>/dev/null
        if [ -n "$real" ]; then systemctl enable --now "$real"; fi""")


def make(target, mistake):
    target.root(f"cat > {PLACE}/fault", data=mistake.encode())


def prove(runner, report, here, suffix):
    test = script.parse((here / "standin" / "prove.test").read_text(), "prove.test")
    startup = script.parse((here / "tests" / "startup.test").read_text(), "startup.test")
    caught_all = True
    for mistake, wanted in MISTAKES.items():
        make(runner.target, mistake)
        result = report.run(runner, startup if mistake in AT_STARTUP else test, (mistake or "no mistake") + suffix, "CAUGHT" if mistake else "FAIL")
        if wanted is None:
            right = not result.failures
        else:
            right = len(result.failures) == 1 and re.search(wanted, result.failures[0])
        if not right:
            report.say(f"      ^ THE RIG SHOULD HAVE SAID: {wanted or 'nothing, this one is right'}")
            caught_all = False
    make(runner.target, "")
    return caught_all
