//! Telling systemd that the shell is ready and alive.

use std::env;
use std::os::unix::net::UnixDatagram;

use headland_speech::Health;

/// What to tell systemd. Without "READY" and "WATCHDOG" it starts the shell
/// again: at first after TimeoutStartSec, later after WatchdogSec. The rule is
/// at the top of speaker.rs.
pub fn report(health: Health) -> &'static str {
    match health {
        Health::Working => "READY=1\nWATCHDOG=1\nSTATUS=Speaking",
        // Starting again would not bring a device.
        Health::NoDevice => "READY=1\nWATCHDOG=1\nSTATUS=Silent: waiting for a sound device",
        Health::NoAnswer | Health::Broken => {
            "STATUS=Silent: the voice or the sound device is not working"
        }
    }
}

/// Does nothing when systemd did not start the shell.
pub fn notify(state: &str) {
    if let (Some(path), Ok(socket)) = (env::var_os("NOTIFY_SOCKET"), UnixDatagram::unbound()) {
        let _ = socket.send_to(state.as_bytes(), path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_an_answer_the_watchdog_runs_out() {
        for (health, well) in [
            (Health::Working, true),
            (Health::NoDevice, true),
            (Health::NoAnswer, false),
        ] {
            assert_eq!(report(health).contains("WATCHDOG=1"), well, "{health:?}");
            assert_eq!(report(health).contains("READY=1"), well, "{health:?}");
        }
    }
}
