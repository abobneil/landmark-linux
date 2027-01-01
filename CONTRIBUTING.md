# Contributing to Headland

Thank you for wanting to help. Headland is at an early stage: a first speaking shell starts on a test computer, and no app is built yet. What the project needs most right now is experience and ideas.

## Who we want to hear from

- People who are blind or have low vision. Your experience of using, installing and repairing a computer is the expertise this project is built on.
- Family members and friends who help someone with their computer, in person or from a distance.
- People who build or maintain accessibility software, Linux distributions, remote assistance tools or AI agents.

You do not need to be a programmer to contribute.

## How to contribute now

Open an issue at https://github.com/abobneil/headland-os/issues. Before you do, search the existing issues to see whether someone has already raised the same thing, and add to that issue if so.

When you start a new issue, GitHub offers a short form for each of the three kinds below. Most questions on each form are optional. You can also start from a blank issue.

Useful issues at this stage:

- **A problem you have lived.** Describe a moment when a computer stopped you and you needed sighted help. Say what you were trying to do, what you were using, and where it went wrong.
- **An idea.** Describe what Headland should do and who it would help.
- **A correction.** If the README or another document is wrong, unclear or uses language that does not fit, say so.

Please leave out private details about yourself or the people you help, such as full names, addresses or medical information. Issues are public.

If you have found a security or privacy vulnerability, do not open an issue. Follow the [security policy](SECURITY.md) to report it privately.

## Make your contribution accessible

Many of the people reading your issue or pull request use a screen reader, a braille display or magnification. Anything you contribute has to work for them.

- Paste text as text. Do not post a screenshot of an error message, a terminal or a settings window in place of the words in it.
- If an image is needed, describe what it shows in the alt text or in the sentence next to it.
- Describe an interface by what it says and does, not only by how it looks. "The Install button, third in the tab order" is better than "the green button on the right".
- Do not rely on colour, position or layout alone to carry meaning.
- Use headings in order, real lists, and link text that says where the link goes. Avoid "click here".
- Do not use drawings made of text characters. A screen reader reads them out one symbol at a time.
- Write plainly. Spell out an abbreviation the first time you use it.

## Pull requests

Changes to the documents in this repository are welcome as pull requests.

1. For anything larger than a small fix, open an issue first so the change can be discussed before you do the work.
2. Fork the repository and make your change on a new branch.
3. Keep each pull request to one subject.
4. In the description, say what you changed and why. If the change affects something a person will hear, feel or see, say how you checked it, including which screen reader, braille display or magnifier you used. A new pull request starts with headings for these and a short checklist.

## Building and testing the shell

The shell is written in Rust and is one file that needs nothing else on the computer: the voice and the sound library are inside it. You need Rust from [rustup](https://rustup.rs) and a 64-bit PC with Debian 13 or a newer system that has `apt`. Put `tools/debian-13.sh` in front of each `cargo` command. The first time, it fetches the compiler and the sources of those two from Debian into `~/.cache/headland-build`, which takes about half a minute and 370 MB.

- `tools/check.sh` checks the form of the code, looks for common mistakes, runs all tests and builds the program. All of it must pass.
- `tools/debian-13.sh cargo test` runs only the tests. They need no sound hardware. The tests in `crates/shell/tests/spoken_words.rs` press keys and check the exact words that the shell hands to the voice. A change to what a person hears belongs in those tests. They run with a voice and a sound device that are not real, so they cannot show that a loudspeaker played the words; only a test on a real computer can.
- `appcheck.json` has the limits for speed, memory and size: the shell must be ready to speak within 30 milliseconds. Our own automatic check measures them. To look yourself, run `time HEADLAND_AUDIO_DEVICE=null target/release/headland-shell --check`, which starts the shell, speaks its greeting into nothing and ends.
- `HEADLAND_TARGET=user@computer tools/install.sh` builds the shell and installs it on a Debian 13 computer over SSH. That computer then starts straight into Headland, so use one that is meant for testing. The top of the script lists the settings and how to remove the shell again.

The code has three parts:

- `crates/structure` says what a place contains and what can be done there. It knows nothing about sound or pictures.
- `crates/speech` holds the speech queue, the voice and the sound device.
- `crates/shell` holds the launcher, the keys, the words made from the structure, and the picture made from the same structure.

What Headland installs on a computer is in `system`, laid out as it is there.

## How we treat each other

Everyone taking part is expected to follow the [code of conduct](CODE_OF_CONDUCT.md). In short:

- Be respectful and patient. People here have very different levels of sight, technical knowledge and experience.
- Do not assume what a blind or low-vision person can or cannot do. Ask.
- Disagree with ideas, not with people.

## License of your contributions

Headland is licensed under the GNU General Public License, version 3 or any later version. By contributing, you agree that your contribution is released under the same license. The full text is in [LICENSE](LICENSE).

Only contribute work that you wrote yourself or that you have the right to submit under this license.
