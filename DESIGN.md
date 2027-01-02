# Headland design

This document records the design agreed for Headland in January 2027. A first speaking shell exists, and most of what is described here is not built yet. It says what Headland is meant to be, what has been decided, and what is still open.

## The principle

Headland is designed for people who cannot see. It is not a desktop designed for sighted people and made accessible afterwards.

Every other decision in this document is tested against that sentence.

## Who it is for

The first release is for an experienced screen reader user who is moving from Windows, with a trusted person helping from a distance. It is designed and tested with a blind person who has used screen readers for decades.

Later stages will add people who are not technical, people who have recently lost their sight, and people with low vision. Each stage opens only when people from that group are testing it. Until then Headland makes no claims about serving them.

## How the interface works

On an ordinary desktop, an app draws a picture and a screen reader works out what the picture means. Headland reverses this.

- **Structure comes first.** An app states what it contains and what can be done there.
- **Speech and braille are produced directly from that structure.** Nothing is read off a screen.
- **The picture on the screen is generated from the same structure.** It exists for a sighted helper.

The shell follows these rules:

- One place at a time. There are no overlapping windows, and nothing needs a mouse.
- Every place is a list, a document or a form.
- The same commands work everywhere, including "where am I" and "what can I do here". By default they follow NVDA's commands, because that is what many experienced users already know.
- Every list can be searched before it is browsed.
- Help is available at every point.
- Nothing takes focus away. Notifications wait in a queue and announce themselves with a sound.
- It is built for expert speed and is never simplified for beginners.
- One command turns the screen off and on. The display itself powers down, which saves battery and keeps what is on it private. The change is spoken, and "where am I" says when the screen is off. A setting decides whether the screen is on or off when the computer starts, and every restart follows it.

No part of the interface counts as finished until the blind tester is faster in it than with a screen reader on Windows for the same task.

The first release takes input from the keyboard only. Using Headland by voice comes later. Braille output is part of the design from the start, but Headland will not claim that braille works until a braille user has tested it.

## Setting up on the first day

The first time Headland starts, it asks how the owner wants to use it, before anything else has to be learned. Nobody should have to search through Settings to get a computer that suits them.

**Two parts.** Installing needs a sighted helper once. The helper may also enter the Wi-Fi network and the time zone. Then the computer turns itself off, and the next start belongs to the owner and needs no sight. Voice, behaviour, PIN, fingerprint, remote help and the AI assistant never appear in the helper's part.

**Before the first question,** Headland makes sure that it is heard. It plays three rising tones and asks for Enter. Without an answer it repeats the question more slowly, in another voice and a little louder up to a safe limit, and tries every sound output in turn. If nobody answers, it never chooses for the owner. After 30 minutes it says that it is turning off, and turns off.

**The way through** is the same for everybody and should take about five minutes.

- Every question is a list. Up and Down play the answers, Enter takes the one heard last, and Escape goes back one question. The recommended answer comes first, and the last one skips the rest.
- A question that changes nothing is not asked, and a question appears only once Headland can do what it asks about.
- The order is voice, speed and volume, then a short practice, then how Headland behaves, then Wi-Fi and time zone, and the PIN last.
- At most four voices are compared, with the same sentences. The speed is changed while Headland reads, and each voice remembers its own.
- How Headland behaves covers only settings that change the whole computer, such as how much is read while typing, whether the screen starts on or off, what the volume keys change and what media does while Headland speaks.
- Five commands are practised: stopping the speech, "where am I", "what can I do here", repeating the last words and undoing changes to the speech. If another key is pressed, Headland names it and says where the right one is. After three tries it offers to go on.

**Skipping the rest stops at the PIN.** The owner can go on without one, but only after hearing what that means.

**The emergency code.** The disk is always encrypted. If the security chip ever refuses to unlock it, an emergency code does. Headland writes the code to a USB stick, which then only has to be plugged in. It says to keep the stick away from the computer, because both together open the disk. Until there is such a stick, it reminds the owner once a week.

**Nothing is final.** Every answer is kept at once, so after a break the setup goes on at the same question. At the end the owner is in the list of programs. The setup can be started again from Settings, as a whole or in parts, and an old answer stays until a new one is chosen.

Headland speaks about itself without "I". The first words are: "Hello. This is Headland. If you hear these words, press Enter. That is the large key at the right edge of the letters."

### With more than one person, later

- Only the owner adds an account and gives it a name. The new person goes through the setup at their first sign-in and chooses everything else. It changes nothing for the others. The owner can remove an account but cannot open what is in it.
- The sign-in screen asks "Who is there?" in one calm voice, and then speaks each name in that person's own voice and speed.
- How Headland speaks and behaves, the sound output, trusted helpers and the AI assistant belong to each person. Accounts, updates, the time zone, and the volume and screen before signing in belong to the computer, and only the owner changes them. Anyone may join a new Wi-Fi network.

## Playing sound and video

This covers music, podcasts, talking books and the sound of videos. None of it is built yet. One rule stands above the others: nothing that plays may drown out Headland's voice.

- **Two volumes.** Speech and media each have their own. The volume keys change the speech, and together with the command key they change the media. Headland says which one it was, for example "Media volume 40".
- **Media makes room for speech.** Music and videos get quieter while Headland speaks. Podcasts and talking books pause and go on from a moment earlier, because two voices at once are hard to follow.
- **The owner can change both.** One setting decides whether the volume keys always change the speech or change whatever is playing. Another decides whether spoken media pauses or only gets quieter.
- **The play and pause key works everywhere,** whatever app the owner is in. The key that stops speech stops only Headland's voice.
- **One thing plays at a time.** Starting a podcast pauses the music.
- **The volume of media is limited by the volume of speech,** so that speech can always be heard over it.
- **Audio description** in a video is turned on by itself if there is one.

Speech has the sound device to itself today. The part that mixes speech and media comes with the first app that plays something, and it must not delay speech.

## What Headland owns and what it adopts

The rule: own everything the person touches and everything that enforces trust. Adopt what they never touch.

Headland owns:

- every app, built one at a time
- the shell and its reading commands, which are the only screen reader on the system
- the startup sequence, the system image, updates, rollback and recovery
- the installer and first-run setup
- the service that lets trusted people help
- the broker that controls what AI agents may do
- the permission and confirmation system

Headland adopts:

- the kernel, drivers and system libraries, from Debian stable, so that an established security team patches them
- engines that sit underneath its own apps: web rendering, office file formats, media playback and text recognition
- the display layer that puts an app on the screen
- cryptography and sign-in mechanics, from established, audited components

No software built for sighted use runs on Headland, not even as a temporary measure. Until Headland has its own browser and email, it will not replace a person's existing computer.

When Headland fixes something in a part it adopted, it ships the fix at once and also offers it to the original project.

Other people may write apps for Headland. They must use Headland's structure interface, and they run in a sandbox and ask for each kind of access.

## Never silent

For a person who cannot see, a computer that stops speaking has stopped working.

- The system is a sealed, signed, read-only image, kept in two copies. An update is installed to the spare copy. If the new copy fails to start, or fails a speech check at startup, the computer returns to the old one.
- Every prompt speaks. That includes signing in and the disk recovery prompt, which appear before the system has fully started.
- A watchdog restarts the speech and sound services if they fail.
- A built-in check confirms that sound reached the sound device.
- The recovery environment is Headland's own speaking shell.
- Everything works with no AI and no network connection.

## Instant and small

A wait without a sound is worse than a wait on a screen, because nothing shows that the computer is working.

- The shell and every app are ready within 30 milliseconds of being started.
- Every key press gets an audible response within 50 milliseconds. Work that takes longer says at once that it has started.
- The shell and each app are one compiled file that brings what it needs, with few dependencies. Headland has no Electron apps, and nothing in it needs Node or Python to run.
- Start time, memory and size have limits that are measured before every change is accepted. A limit may go down and never up.

## Security: nothing is trusted by default

No person, program, agent, network or server is trusted by default. That includes helpers the owner has invited, the AI assistant, installed apps and Headland's own servers. Each must prove who it is, receives the least access the task needs for a limited time, and is logged where the owner can hear it.

The owner of the computer is always the final authority. There is no mode in which a relative or carer can overrule the owner or act without their knowledge.

### The threats, in order of priority

1. A stranger talks the owner into granting remote access.
2. The AI assistant is manipulated by something it reads, such as a web page or an email.
3. A real helper oversteps, or the owner is pressured into granting access.
4. A malicious or careless app.
5. A lost or stolen computer.
6. A tampered update, or the project's own systems being compromised.
7. An AI provider, or Headland's servers, seeing private content.

### Help from trusted people

- A helper's device must be enrolled in advance, in person or after a waiting period. There are no one-time codes to read out to a caller.
- Every session starts at "watch and listen". It rises to "control" or "administer" only when the owner presses a key combination on the physical keyboard. Each grant expires, after 30 minutes by default.
- Everything a helper points at or does is spoken to the owner.
- Nobody can connect while the owner is away.
- One key combination calls an enrolled helper even when speech has failed, and confirms with beeps.
- During a session the system refuses to add or remove helpers, change security settings or open the password manager.
- Sessions are encrypted from one device to the other. A small rendezvous server only introduces the two devices and cannot read a session. Anyone can run their own.
- The helper's side is a web page that works in any modern browser.

### Help from AI

- In the first release the assistant describes, explains and guides. Acting on the computer is off by default and marked experimental.
- The assistant works from each app's structure, not from pictures of the screen.
- The owner chooses the AI provider and uses their own account, or a local model where the hardware allows. The first provider supported is Anthropic's Claude, alongside a standard interface for local models.
- Nothing leaves the computer until the owner turns a provider on, and each time the screen is sent, that is announced.
- Every agent reaches the computer through one broker that Headland owns. The broker grants "read" and "act" separately, asks for approval by a press on the physical keyboard, and keeps a log the owner can review.

### Prompts that cannot be faked

Security prompts use a reserved voice and sound that no app, helper or agent is able to produce. Approvals that matter need a press on a physical control that the owner has set up, which a helper or an agent cannot send. In the first release that is the computer's own keyboard. Later a switch connected by cable counts just as much, but one connected by Bluetooth does not. A voice alone never approves anything serious.

Nothing requires two keys at once: every key combination also has a way that needs only single presses.

### Signing in

- The disk is encrypted and is unlocked by the computer's security chip.
- The owner signs in with a fingerprint or a short PIN, unless they decided during the setup to go without one. The sign-in screen speaks. Typing a PIN gives a sound for each key without saying the digit, and spoken digits can be turned on.
- Wrong attempts are limited by the security chip.

### Updates

- Updates are signed with a key held on a hardware security key by the project's designer.
- Builds can be reproduced by anyone, and every release is recorded publicly.
- Updates install to the spare copy by themselves and take effect at the next restart, with an announcement of what changed. The owner can go back with one command.

### Privacy and leaving

- Headland sends nothing about its use to anyone. Diagnostics leave the computer only when the owner chooses to send them, after hearing what they contain.
- Everything the owner creates is stored in ordinary open formats, with a one-step export. Nobody's data depends on Headland continuing to exist.

## How Headland is built

Headland's code is written and reviewed by AI agents, directed by a sighted designer, and tested by a blind expert before every release. No human reviews the code.

These safeguards stand in for human code review:

- Every app has tests of the form "press these keys, expect these exact spoken words". They run on every change.
- Anything that touches speech, signing in, updates or remote help is reviewed by a different AI model, from a different company than the one that wrote it.
- Headland does not write its own cryptography or sign-in mechanics.
- The blind tester works with real software that is changed in response to what the tester finds, not with mock-ups.
- A second agent that did not write a change reviews it for speed, needless code and new dependencies.
- An independent human security review takes place before any public release.

Headland is free software and nothing is sold: no paid edition, no paid support, no preloaded computers and no paid help or AI service.

## Hardware

Headland will publish a short list of computers it has been tested on. A computer qualifies only if its verified startup and its security chip can be relied on.

No computer's firmware speaks today. Installing Headland therefore needs a sighted person once, to change firmware settings. Firmware that speaks is a long-term goal.

## What comes first

1. A sealed image built on Debian starts on the development laptop, and Headland's shell speaks, with a launcher, settings, help, a command that turns the screen off and a passing sound check.
2. The setup on the first day, with the settings that exist by then. It grows with every new setting that belongs in it.
3. The notes app, which is the blind tester's first test.
4. Files and reading.
5. The browser, the first large app.
6. Email.
7. Office documents.

More than one user on a computer comes later and has no place in this order yet.

The order after the third step may change with what the tester uses most.

## Later: using Headland by voice

An owner who chooses to can do everything by speaking, from opening an app to writing in it. For example: "Open Notes. Create a new note. Write today I read 1984. It was a great book. Tomorrow I'm going to read Moby Dick."

- Voice is a choice and is off until the owner turns it on. The keyboard always works as well.
- Each place already states what it contains and what can be done there. Spoken commands come from that same structure, so they work in every app and need no AI assistant.
- Speech is recognized on the computer itself, without a network connection. Recordings are not kept.
- The microphone listens only while the owner holds down a key. For longer dictation, one press starts it and another stops it. One sound says that it is listening and a different one that it has stopped.
- There are two talk keys. One only writes and the other only gives commands, so Headland never guesses which was meant. After a command, the word "write" turns the rest into text. The blind tester also tries a version with one key before this is settled.
- Headland reads back what it wrote and says what it did, because a wrong word cannot be seen. Correcting a word and undoing a command work by voice too.
- Anything that can be undone, such as deleting a sentence, happens at once. Sending, deleting for good and shutting down ask first.
- Passwords are not dictated unless the owner turns that on.
- Someone who can use one switch, such as a large button or a foot pedal, uses it to start and stop listening and to approve. Someone who can use none starts listening with a spoken phrase. Their serious approvals need a second device that they control, because a voice can be recorded or imitated.

The notes app is the first place to try it, once it works well from the keyboard.

## Not decided yet

- The default voice and speech rate. Headland ships only voices it has the right to distribute. eSpeak NG is the starting default, and an owner may add a voice they have licensed.
- Which computer is the first on the supported list.
- How early braille must be proven.
- How someone who can use no switch and has no second device gives serious approvals.
- What happens when somebody forgets their PIN, and what becomes of a person's files when their account is removed.

## Before any public release

- At least three more testers: a braille user, a low-vision user and a person who is not technical.
- An independent human security review.
- A lawyer's check of the name.
