//! Fork (online): LAN races of GT4 and Spec II between PCs, with no address typed in.
//!
//! The game's virtual network adaptor (`native/dev9.cpp`) carries Ethernet frames as UDP datagrams. PCs on the same
//! network find each other through the network's broadcast address. PCs in different homes find each other through a
//! private network such as Tailscale: the launcher reads the tailnet's online devices (`tailscale status --json`) and
//! passes their addresses to the game (`GT4_NET_PEERS`); the game sends to each and keeps talking to the one that answers.
//! The game accepts frames only from private addresses (the home network and Tailscale's 100.64.0.0/10) unless a peer
//! was named, so an open port lets no stranger in.

use std::path::Path;

use serde_json::Value;

/// The LAN switch on the General page.
pub const SETTING: &str = "lan";

/// One online device of the player's tailnet that could be running the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailnetPeer {
    pub name: String,
    pub address: String,
}

/// The online devices of a tailnet, from `tailscale status --json`: each peer's host name and first IPv4 address. This
/// PC (`Self`), offline devices and phones are left out (the game runs on Windows and Linux).
pub fn tailnet_peers(status_json: &str) -> Vec<TailnetPeer> {
    let Ok(status) = serde_json::from_str::<Value>(status_json) else {
        return Vec::new();
    };
    let Some(peers) = status.get("Peer").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<TailnetPeer> = peers
        .values()
        .filter(|peer| peer.get("Online").and_then(Value::as_bool) == Some(true))
        .filter(|peer| {
            let os = peer.get("OS").and_then(Value::as_str).unwrap_or("");
            os.eq_ignore_ascii_case("windows") || os.eq_ignore_ascii_case("linux")
        })
        .filter_map(|peer| {
            let address = peer
                .get("TailscaleIPs")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(Value::as_str)
                .find(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())?;
            let name = peer.get("HostName").and_then(Value::as_str).unwrap_or(address);
            Some(TailnetPeer { name: name.to_string(), address: address.to_string() })
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// The game's variables for a LAN session: the adaptor on, the LAN menus overlay (Spec II only: GT4 shows Multi-LAN Race
/// itself) and the tailnet peers. Peers the player set by hand in `GT4_NET_PEERS` (passed through from the launcher's own
/// environment) come first.
pub fn environment(overlay: Option<&Path>, peers: &[TailnetPeer], named: Option<&str>) -> Vec<(String, String)> {
    let mut environment = vec![("GT4_NET".to_string(), "1".to_string())];
    if let Some(overlay) = overlay {
        environment.push(("GT4_DISC_OVERLAY".to_string(), overlay.display().to_string()));
    }
    let mut list: Vec<String> = named
        .unwrap_or("")
        .split([',', ' ', ';'])
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect();
    list.extend(peers.iter().map(|peer| peer.address.clone()));
    if !list.is_empty() {
        environment.push(("GT4_NET_PEERS".to_string(), list.join(",")));
    }
    environment
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"{
        "Self": { "HostName": "this-pc", "OS": "windows", "Online": true, "TailscaleIPs": ["100.64.0.1"] },
        "Peer": {
            "nodekey:a": { "HostName": "Desk", "OS": "windows", "Online": true, "TailscaleIPs": ["fd7a:115c::5", "100.101.1.2"] },
            "nodekey:b": { "HostName": "phone", "OS": "iOS", "Online": true, "TailscaleIPs": ["100.101.1.3"] },
            "nodekey:c": { "HostName": "away", "OS": "windows", "Online": false, "TailscaleIPs": ["100.101.1.4"] },
            "nodekey:d": { "HostName": "box", "OS": "linux", "Online": true, "TailscaleIPs": ["100.101.1.5"] }
        }
    }"#;

    #[test]
    fn online_pcs_of_the_tailnet_are_found() {
        assert_eq!(
            tailnet_peers(STATUS),
            vec![
                TailnetPeer { name: "box".into(), address: "100.101.1.5".into() },
                TailnetPeer { name: "Desk".into(), address: "100.101.1.2".into() },
            ]
        );
    }

    #[test]
    fn no_tailnet_means_no_peers() {
        assert!(tailnet_peers("").is_empty());
        assert!(tailnet_peers("{}").is_empty());
        assert!(tailnet_peers(r#"{"Peer": null}"#).is_empty());
    }

    #[test]
    fn the_session_variables() {
        let peers = [TailnetPeer { name: "Desk".into(), address: "100.101.1.2".into() }];
        let environment = environment(Some(Path::new("C:/x/lan-menus.overlay")), &peers, Some("192.168.1.9:31801, pc2"));
        assert_eq!(environment[0], ("GT4_NET".into(), "1".into()));
        assert_eq!(environment[1], ("GT4_DISC_OVERLAY".into(), "C:/x/lan-menus.overlay".into()));
        assert_eq!(environment[2], ("GT4_NET_PEERS".into(), "192.168.1.9:31801,pc2,100.101.1.2".into()));
        assert_eq!(super::environment(Some(Path::new("o")), &[], None).len(), 2);
        // GT4 needs no overlay: only the adaptor.
        assert_eq!(super::environment(None, &[], None), vec![("GT4_NET".to_string(), "1".to_string())]);
    }
}
