<!-- app-standard:start -->
## How we build

Headland follows its owner's rules for all apps. These matter most:

- **Instant.** The shell is ready to speak within 30 ms, and every key gets a response within 50 ms.
- **Small.** One compiled file with nothing to install first. No Electron. A new dependency needs a reason.
- **Checked.** `appcheck.json` holds the limits. `appcheck` measures the release build on every pull request; if you have it, run it before you call work done. Never raise a limit, drop a check or change what it measures.
- **Reviewed.** A second agent reviews every pull request for speed and needless code. Fix what it finds. After three failed attempts, stop and show the owner the measurements.
<!-- app-standard:end -->

How to build and test is in [CONTRIBUTING.md](CONTRIBUTING.md). What Headland is meant to be is in [DESIGN.md](DESIGN.md).
