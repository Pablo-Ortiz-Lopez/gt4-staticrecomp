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

/// What the LAN tab shows of Tailscale: whether it is installed, whether it answered (running and signed in), and the
/// tailnet's online PCs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TailscaleState {
    pub installed: bool,
    pub running: bool,
    pub peers: Vec<TailnetPeer>,
}

pub fn tailscale_state() -> TailscaleState {
    let program = tailscale_program();
    let mut command = Command::new(&program);
    command.args(["status", "--json"]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match command.output() {
        Ok(output) if output.status.success() => TailscaleState {
            installed: true,
            running: true,
            peers: lan::tailnet_peers(&String::from_utf8_lossy(&output.stdout)),
        },
        Ok(_) => TailscaleState { installed: true, running: false, peers: Vec::new() },
        Err(_) => TailscaleState::default(),
    }
}

/// One IPv4 address of this PC and the network adapter it belongs to (its name as Windows shows it, for example
/// "Wi-Fi" or "wg0"), so a player can tell the others which address to add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAddress {
    pub adapter: String,
    pub address: String,
}

/// The IPv4 addresses of the network adapters that are up, loopback left out.
#[cfg(windows)]
pub fn local_addresses() -> Vec<LocalAddress> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buffer: Vec<u64> = Vec::new();
    for _ in 0..3 {
        buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer is `size` bytes, 8-byte aligned, and the call fills it with a linked list inside it.
        let result = unsafe {
            GetAdaptersAddresses(u32::from(AF_INET.0), flags, None, Some(buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()), &mut size)
        };
        match result {
            0 => break,
            111 => continue, // ERROR_BUFFER_OVERFLOW: `size` now says how much is needed.
            _ => return Vec::new(),
        }
    }
    let mut out = Vec::new();
    let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: every pointer followed below was written by GetAdaptersAddresses into `buffer`, which outlives the walk.
    unsafe {
        while !adapter.is_null() {
            let item = &*adapter;
            if item.OperStatus == IfOperStatusUp && item.IfType != IF_TYPE_SOFTWARE_LOOPBACK {
                let name = item.FriendlyName.to_string().unwrap_or_default();
                let mut unicast = item.FirstUnicastAddress;
                while !unicast.is_null() {
                    let socket = (*unicast).Address.lpSockaddr;
                    if !socket.is_null() && (*socket).sa_family == AF_INET {
                        let ipv4 = &*socket.cast::<SOCKADDR_IN>();
                        let octets = ipv4.sin_addr.S_un.S_un_b;
                        let address = std::net::Ipv4Addr::new(octets.s_b1, octets.s_b2, octets.s_b3, octets.s_b4);
                        if !address.is_loopback() && !address.is_link_local() {
                            out.push(LocalAddress { adapter: name.clone(), address: address.to_string() });
                        }
                    }
                    unicast = (*unicast).Next;
                }
            }
            adapter = item.Next;
        }
    }
    out
}

#[cfg(not(windows))]
pub fn local_addresses() -> Vec<LocalAddress> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pcs_addresses_are_ipv4_with_an_adapter_name() {
        for local in local_addresses() {
            println!("{}: {}", local.adapter, local.address);
            let address: std::net::Ipv4Addr = local.address.parse().expect("an IPv4 address");
            assert!(!address.is_loopback());
        }
    }
}
