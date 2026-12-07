//! Fork (online): the online PCs of the player's tailnet, read from the Tailscale command line (see `gt4l_core::lan`).

use std::path::PathBuf;
use std::process::{Command, Stdio};

use gt4l_core::lan::{self, TailnetPeer};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `tailscale.exe` where the Tailscale installer puts it, else whatever `tailscale` the PATH finds.
fn tailscale_program() -> PathBuf {
    if let Some(folder) = std::env::var_os("ProgramFiles") {
        let installed = PathBuf::from(folder).join("Tailscale").join("tailscale.exe");
        if installed.is_file() {
            return installed;
        }
    }
    PathBuf::from("tailscale")
}

/// The tailnet's online PCs; empty when Tailscale is not installed, not running or not signed in.
pub fn tailnet_peers() -> Vec<TailnetPeer> {
    let mut command = Command::new(tailscale_program());
    command.args(["status", "--json"]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match command.output() {
        Ok(output) if output.status.success() => lan::tailnet_peers(&String::from_utf8_lossy(&output.stdout)),
        _ => Vec::new(),
    }
}
