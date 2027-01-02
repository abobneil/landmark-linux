<img src="assets/icon.svg" width="64" height="64" alt="">

# Headland

An operating system designed for people who cannot see, where the person at the keyboard, the people they trust and AI agents can all work on the same computer together. It is built on Linux and is at an early stage.

## The idea

Most operating systems draw a picture for the eyes, and a screen reader then tries to work out what the picture means. When it guesses wrong, a blind person gets unlabelled buttons, focus that jumps, or silence.

Headland works the other way round. Each app states what it contains and what can be done there. Speech and braille are produced directly from that. The picture on the screen is generated from the same structure, for a sighted person who is helping. On Headland, the screen is the assistive technology.

## What it is meant to do

- **Never go silent.** Headland speaks from the moment the system starts, including signing in, updates and recovery. If an update fails to speak, the computer returns to the version that did.
- **Work the same way everywhere.** One place at a time, and every place is a list, a document or a form. The same commands work in every app. It is built for speed and is never simplified for beginners.
- **Let people you trust help.** A friend or family member you have enrolled in advance can join your session from their own device. You hear everything they point at or do, they get control only when you press a key, and nobody can connect while you are away.
- **Let an AI assistant help, on your terms.** The assistant can describe and explain what is in front of you. Nothing leaves your computer until you choose a provider, and everything works without AI.
- **Trust nothing by default.** Helpers, the assistant, apps and Headland's own servers each get the least access they need, for a limited time. Approvals that matter need a key press on the physical keyboard.

The full design is in [DESIGN.md](DESIGN.md).

## Who it is for

The first release is for experienced screen reader users, and it is designed and tested with a blind person who has used screen readers for decades.

People who are not technical, people who have recently lost their sight and people with low vision come in later stages. Each stage opens when people from that group are testing Headland.

## What it does not do yet

- There is nothing to download. So far a first speaking shell starts on a test computer, with a launcher, settings and help, and no apps.
- Speech comes first. Braille output is part of the design, but Headland will not claim braille works until a braille user has tested it.
- Turning the screen off cuts the power of the built-in display. An external screen that also plays the sound only goes black, because without power it would be silent.
- Magnification and other low-vision features are not part of the first release.
- No computer's firmware speaks today, so installing Headland needs a sighted person once, to change firmware settings.
- Headland runs only apps written for it. Its own browser, email and document apps will be built one at a time, and until they exist Headland will not replace the computer you use now.

Faults and gaps we already know about are in the [list of known limits](docs/known-limits.md).

## How it is built

Headland's code is written and reviewed by AI agents, directed by a sighted designer, and tested by a blind expert before every release. No human reviews the code.

We say this plainly because blind people have good reason to distrust assistive technology that nobody has checked. These safeguards stand in for human code review:

- Tests check the exact words Headland speaks, on every change.
- Anything that touches speech, signing in, updates or remote help is reviewed by a second AI model from a different company.
- Headland builds on established components for cryptography and signing in, and does not write its own.
- An independent human security review takes place before any public release.

## The name

A headland is a point of high land that reaches out into the sea. It does not move, so anyone finding their way along a coast can use it to work out where they are. Headland aims to be that for a computer: the same familiar reference points every time, whoever is helping.

## Contributing

You do not need to be a programmer to help. The project most needs to hear from people who are blind or have low vision, and from the people who help them. See the [contributing guide](CONTRIBUTING.md).

## License

Headland is free software, licensed under the GNU General Public License, version 3 or (at your option) any later version. The full text is in [LICENSE](LICENSE).

Software that Headland bundles from other projects keeps its own license. The shell contains, in Debian's versions, the eSpeak NG voice (GNU General Public License, version 3 or later), the ALSA library and the GNU C Library (GNU Lesser General Public License, version 2.1 or later), and the sonic library (Apache License 2.0). The letters of its picture are made from Terminus Font by Dimitar Toshkov Zhekov (SIL Open Font License, version 1.1). [That license](crates/shell/font/OFL.TXT) is installed with the shell.
