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

Before each test the rig puts the settings that a person can change back to what they are at first. If a test needs others, name them in a line under the title, as they are in Headland's file: `Settings: rate=300, volume=20`. `Settings: none` is a computer that Headland was just installed on, where it asks whether the person hears it. After the last test the settings are what they were before the run.

What you can do:

- `press Down`. Keys have their usual names: `Enter`, `Escape`, `Tab`, `Home`, `Left`, `F1`, `a`. Join keys that are held together with a plus sign: `press Insert+Tab`, `press Caps Lock+Tab`, `press Ctrl+Alt+F2`.
- `press Ctrl+Alt+F1 at the text console`, for keys that go to another console and not to Headland.
- `type "some words"`.

What you can expect:

- `expect "Settings, 2 of 4"`. These exact words, with the same capitals and punctuation. Each line is one utterance: one thing the shell says in one go. Several lines after one key press mean several utterances in that order.
- `expect interrupted "Settings, 2 of 4"`. The shell begins to say this, and the next key press cuts it off.
- `expect interrupted sound`. The same for the startup sound. The next key press comes a tenth of a second into it.
- `expect unspoken "Settings, 2 of 4"`. The shell means to say this, but a key press comes before it begins. This line goes before `expect interrupted sound`.
- `expect paused "Settings, 2 of 4"`. The shell begins to say this, and the next key press holds it. A later `expect the rest`, after the key press that lets it go on, checks that the words go on where they were.
- `expect unheard "Settings, 2 of 4"`. The shell says this to a sound device that the rig does not hear.
- `expect failure of "Settings, 2 of 4"`. The shell reports that it could not speak this.
- `expect a sound`. The sound at startup, right after the restart, or the one after a key press whose answer takes a moment. It has to be audible and short, but the rig does not check what kind of sound it is. After a key press, add `within the key to sound limit`.
- `expect the screen on` and `expect the screen off`. Off means that the laptop's own panel has no power and no light, and that no picture is left in the memory that the screens show. It also has to have been so before the last words began, because they may say so. So these lines come after words, and not right after `restart the computer`.
- `expect a caption` and `expect no caption`. These and the two before come after the words. The rig only looks whether there is a caption on a screen that is on, not what it says.
- `expect silence for 2 seconds`. Nothing is said for that long.
- `expect "Settings, 2 of 4" within the key to sound limit`. The limit for this one key press is the one in `rig/limits.py`.
- `expect key to sound within the limit`. This is the last step of a test with at least 20 key presses. It judges the delays of all of them together, against the limit in `rig/limits.py`.

Add a time limit with `within 300 milliseconds` or `within 2 seconds`. It counts from the key press to the moment the sound is heard, and for a second utterance from the end of the first. Without one, the limit is half a second after a key press and five seconds after a restart.

If a test changes how fast Headland speaks, say so on the next line: `speech is now 220 words a minute`. The sound is compared with speech of that speed. `pitch is now 60 percent` does the same for the pitch.

You never have to say what should not happen. Anything else the shell says, speech that is cut off or could not be spoken, a pressed key it does not receive and a sound that nothing explains all fail the test.

## Running the tests

Copy `local.conf.example` to `local.conf` and fill it in once. Then:

- `./run` runs every test.
- `./run tests/launcher.test` runs one.
- `./run --repeat 10` runs them ten times.
- `./run --keep` keeps the evidence of tests that passed too.

It waits for its turn if someone else is using the laptop. It prints the checksum of the shell it tests, and stops if the shell is replaced during the run. At the end it prints each test with `PASS` or `FAIL`, the reason for each failure with the line of the test, and the delays. `RIG PROBLEM` means that the rig could not do its job, and says nothing about Headland.

The exit code is 0 when everything passed, 1 when a test failed and 2 for a rig problem.

Each run leaves a folder in `results/`, which git ignores. A failed test keeps its speech trace, its sound recording, a picture of the screen and `timeline.json`, which says where in the recording each event of the trace belongs. After the last test the rig also saves a picture of the screen, `screen-1.png`. Nobody checks it unless you look.

## What is needed

- On the KVM's computer: Python 3.12 or later, pyserial and ffmpeg. The KVM's keyboard has to be a CH9329 chip, as in the NanoKVM-USB.
- On the laptop: ssh for a user who can use sudo without a password, `espeak-ng` and `python3` for the tests themselves, and Headland running as `headland-shell.service` with its speech trace on and `HEADLAND_CAPTIONS=always`. Its sound has to go to the HDMI port.

The voice, speed and pitch in the settings have to be the ones the shell uses. `rig/config.py` lists every setting.

Headland itself needs neither Python nor anything in this folder. This is a test tool, and nothing of it is shipped.

## How the sound is proven

The rig asks the laptop's own eSpeak NG for the same words at the same speed, and compares the recording with that, a tenth of a second at a time. It compares how loud each band of pitch is from moment to moment, which is what an ear goes by. Comparing the waves themselves does not work: inside a running shell eSpeak NG never makes exactly the same wave twice.

The right words differ from the reference by 1 to 3 decibels in the worst tenth of a second. Words that differ in a single digit differ by 10 or more there. The limit is 6.5.

- Silence, a tone, other words, clipping and a sound that nothing in the trace explains all fail.
- A wrong speed fails from about 5%, and from about 3% in long texts.
- A dropout of 8 milliseconds or more inside a loud part is found about 7 times out of 10. Shorter ones, and ones next to a natural pause, are often missed.
- When a key only stops the speech, the recording has to be silent 150 milliseconds later. The rig presses the key while the old words are loud, so that the silence proves something. When the key also starts new words, old ones that go on quietly underneath may be missed.

The rig asks the laptop for the time all through a test and trusts the fastest answers, so it can place each event of the trace in the recording to within a few milliseconds.

"Key press to sound" is measured on one clock only, from sending the key into the KVM to the sound arriving from it. It includes the delay of the KVM and the recording, so a person at the laptop waits less. Presses that interrupt other words are left out, because there the first sound cannot be told exactly.

## Limits for speed

`rig/limits.py` is the only place for them, and nobody raises one to make a test pass.

- **Key to sound:** at most 50 milliseconds in the shell itself, for 95 of 100 key presses. `tests/key-to-sound.test` checks it. The test first stops the shell and measures what the KVM and the recording add: a small program on the laptop notes when each key arrives, and plays clicks at times it knows. That delay is taken off and printed separately. A result that is too close to the limit to be sure fails too.
- **Start of the kernel to the first spoken word:** measured at every `restart the computer` and printed. It has no limit yet.

## Checking the rig itself

- `python3 -m unittest discover -s selftest` checks the parts that need no laptop.
- `./run --prove` puts a small stand-in for the shell on the laptop, lets it make one mistake after another, and checks that the rig gives the right reason for each. If the real shell is installed, it steps aside and is put back.
- `./run --remove-stand-in` cleans up if a run was broken off: it puts back what the person had chosen and the text console that was in front, and starts the real shell if it ran before. Runs normally do that themselves, but not one that ends while the laptop restarts. The rig says so. Until then a note of it stays on the laptop in `/var/lib/headland-rig`. After Ctrl+C, wait two minutes: the KVM's computer notices at the end of the test it is in.

## What it does not prove

- The sound is taken from the HDMI port. The laptop's own speakers and headphone socket are not tested.
- It shows that the sound is that of the right words, not that they are pleasant or easy to understand. That is for a blind tester to judge.
- A picture of the screen is saved but not checked. The rig only looks whether the screen is on and whether it shows a caption.
