//! Telling systemd that the shell is ready and alive.

use std::env;
use std::os::unix::net::UnixDatagram;

/// Does nothing when systemd did not start the shell.
pub fn notify(state: &str) {
    if let (Some(path), Ok(socket)) = (env::var_os("NOTIFY_SOCKET"), UnixDatagram::unbound()) {
        let _ = socket.send_to(state.as_bytes(), path);
    }
}
