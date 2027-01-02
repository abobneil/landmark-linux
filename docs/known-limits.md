# Known limits

These are faults and gaps we know about and have not fixed yet. Most need unusual timing or a part that fails. They are listed here so that nobody has to find them out alone.

If you run into one of them, or into something that is missing here, please open an issue.

## Speech

- **The computer's own volume.** Headland does not change it yet. If the speakers are muted or very quiet, Headland cannot be heard.
- **The first start.** Headland uses the computer's usual sound device. It does not search for another one until a device was chosen in Settings.
- **A warning that is no longer true.** If saving a setting fails and the next try works at once, you can still hear "Your settings could not be saved."
- **Shutting down.** Warnings are spoken to the end first. If the disk does not answer and no sound device works either, there can be about 10 seconds of silence before the computer shuts down.

## Screen off

"Screen off" means that Headland has made its picture black and has checked that. These cases are not covered:

- **A screen or graphics driver that breaks afterwards.** If it freezes, or lights up by itself at the very moment of the last check, Headland may not notice.
- **Another program that draws.** Headland cannot stop a program with full rights from drawing on the screen.
- **External screens that stay powered.** An external screen that plays the sound goes black but keeps its power. A second external screen then does too.
- **Temporary storage that is damaged.** If Headland cannot write its notes there, and then fails and starts again, the screen can come back on.
- **Words that are already being spoken.** If the screen comes back on by itself just while "Screen off" is being said, or is part of an answer that is being spoken, the sentence is still finished.
- **Repeating the last words.** Insert+X repeats what was said before, even if it is no longer true. To learn whether the screen is off now, ask where you are with Insert+Tab.
- **A warning that comes late.** If the screen cannot be turned off, you are told after the words that are being spoken.

## For a sighted helper

- **Turning the screen on.** If another screen was plugged in while the screen was off, or you come back from a text console at that moment, "Screen on" can come up to about half a second before the picture is right.
- **Two quick switches between text consoles.** Headland can name the wrong one.

## Typed text

- **On a test computer, the record of a test contains everything that is spoken and typed.** No part of Headland accepts a password yet. This has to be solved before signing in is built.
