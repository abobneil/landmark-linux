# Hardware tests

These tests press real keys on a real computer and check what a person would hear. A test passes only if Headland said exactly the expected words, in order, in time, and the sound of those words really left the computer.

They need a test laptop, a KVM between it and a second computer, and that second computer. A KVM is a device that gives one computer the keyboard, screen and sound of another.

## Writing a test

A test is a plain text file in `tests/` whose name ends in `.test`. This is a whole one:

```
Test: Moving through the launcher

restart Headland
expect a sound within 3 seconds
expect "Headland. Launcher. Notes, 1 of 4." within 3 seconds
press Down
expect "Settings, 2 of 4"
```

Each line is one step. A line that starts with `#` is a note for the reader.

The first step is one of these:

- `restart Headland` starts the shell again. Nothing else on the computer restarts.
- `restart the computer` restarts all of it. Time limits then count from the moment the system begins to load, because Headland cannot make the firmware before it faster.

What you can do:

- `press Down`. Keys have their usual names: `Enter`, `Escape`, `Tab`, `Home`, `Page Up`, `F1`, `a`. Join keys that are held together with a plus sign: `press Insert+Tab`, `press Caps Lock+Tab`, `press Ctrl+Alt+F2`.
- `type "some words"`.
- `type secret "1234"`. The same, for a password or PIN.

What you can expect:

- `expect "Settings, 2 of 4"`. These exact words, with the same capitals and punctuation. Each line is one utterance: one thing the shell says in one go. Several lines after one key press mean several utterances in that order.
- `expect interrupted "Settings, 2 of 4"`. The shell begins to say this, and the next key press cuts it off.
- `expect a sound`. A sound that is not speech, such as the one at startup.
- `expect silence for 2 seconds`. Nothing is said for that long.

Add a time limit with `within 300 milliseconds` or `within 2 seconds`. It counts from the key press to the moment the sound is heard, and for a second utterance from the end of the first. Without one, the limit is half a second after a key press and five seconds after a restart.

If a test changes how fast Headland speaks, say so on the next line: `speech is now 220 words a minute`. The sound is compared with speech of that speed.

You never have to say what should not happen. Anything else the shell says, speech that is cut off, a key it does not receive and a sound that nothing explains all fail the test.

## Running the tests

Copy `local.conf.example` to `local.conf` and fill it in once. Then:

- `./run` runs every test.
- `./run tests/launcher.test` runs one.
- `./run --repeat 10` runs them ten times.
- `./run --keep` keeps the evidence of tests that passed too.

It waits for its turn if someone else is using the laptop. At the end it prints each test with `PASS` or `FAIL`, the reason for each failure with the line of the test, and the delays. `RIG PROBLEM` means that the rig could not do its job, and says nothing about Headland.

The exit code is 0 when everything passed, 1 when a test failed and 2 for a rig problem.

Each run leaves a folder in `results/`, which git ignores. A failed test keeps its speech trace, its sound recording and a picture of the screen there.

## What is needed

- On the KVM's computer: Python 3.12 or later, pyserial and ffmpeg. The KVM's keyboard has to be a CH9329 chip, as in the NanoKVM-USB.
- On the laptop: ssh for a user who can use sudo without a password, `espeak-ng`, and Headland running as `headland-shell.service` with its speech trace on. Its sound has to go to the HDMI port.

The voice, speed and pitch in the settings have to be the ones the shell uses. `rig/config.py` lists every setting.

## How the sound is proven

eSpeak NG makes the same wave every time for the same words and settings, and HDMI carries it unchanged. The rig therefore asks the laptop's own eSpeak NG for the same words and compares the recording with that wave, a tenth of a second at a time. Silence, a tone, other words, a different speed, clipping, a dropout of a few hundredths of a second and an unexpected sound all fail.

The rig asks the laptop for the time all through a test and trusts the fastest answers, so it can place each event of the trace in the recording to within a few milliseconds.

"Key press to sound" is measured on one clock only, from sending the key into the KVM to the sound arriving from it. It includes the KVM's own delay, so a person at the laptop waits slightly less.

## Checking the rig itself

- `python3 -m unittest discover -s selftest` checks the parts that need no laptop.
- `./run --prove` puts a small stand-in for the shell on the laptop, lets it make one mistake after another, and checks that the rig gives the right reason for each. If the real shell is installed, it steps aside and is put back. The stand-in needs `python3` on the laptop.
- `./run --stand-in` runs the normal tests against the stand-in.
- `./run --remove-stand-in` cleans up if a run was broken off. Runs normally do that themselves.

## What it does not prove

- The sound is taken from the HDMI port. The laptop's own speakers and headphone socket are not tested.
- It shows that the words are the right wave, not that they are pleasant or easy to understand. That is for a blind tester to judge.
- The picture on the screen is saved for failed tests but not checked.
