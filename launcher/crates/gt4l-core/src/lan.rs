//! Fork (online): LAN races of GT4 and Spec II between PCs, with no address typed in.
//!
//! The game's virtual network adaptor (`native/dev9.cpp`) carries Ethernet frames as UDP datagrams. PCs on the same
//! network find each other through the network's broadcast address. PCs in different homes find each other through a
//! private network such as Tailscale: the launcher reads the tailnet's online devices (`tailscale status --json`) and
//! passes their addresses to the game (`GT4_NET_PEERS`); the game sends to each and keeps talking to the one that answers.
//! The game accepts frames only from private addresses (the home network and Tailscale's 100.64.0.0/10) unless a peer
//! was named, so an open port lets no stranger in.
//!
//! Tailscale is only the private network the launcher can read by itself. Any other that links the PCs (WireGuard,
//! ZeroTier, Radmin VPN...) works the same once the other PCs' addresses are given on the LAN tab: they are kept in
//! `lan-peers.json` next to `settings.toml` and passed to the game with the others.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The LAN switch (the LAN tab).
pub const SETTING: &str = "lan";

/// The UDP port the game's adaptor uses (`GT4_NET_PORT`, `native/dev9.cpp`).
pub const PORT: u16 = 31800;

const PEERS_FILE: &str = "lan-peers.json";

/// A PC given by hand, as the game reads it: `host` or `host:port` (an IPv4 address or a name), trimmed. Refused: an
/// empty text, spaces, a list, a port outside 1-65535, more than 253 characters.
pub fn parse_peer(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("no address".into());
    }
    if text.len() > 253 || text.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | ';' | '/' | '\\')) {
        return Err(format!("{text} is not one address"));
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (text, None),
    };
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err(format!("{text} is not an address or a PC name"));
    }
    if let Some(port) = port {
        match port.parse::<u16>() {
            Ok(number) if number > 0 => {}
            _ => return Err(format!("{port} is not a port")),
        }
    }
    Ok(text.to_string())
}

fn peers_file(config: &Path) -> PathBuf {
    config.join(PEERS_FILE)
}

/// The PCs given by hand, in the order they were added.
pub fn load_peers(config: &Path) -> Vec<String> {
    fs::read_to_string(peers_file(config))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("peers").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|text| parse_peer(text).ok())
        .collect()
}

fn save_peers(config: &Path, peers: &[String]) -> Result<(), String> {
    fs::create_dir_all(config).map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(&serde_json::json!({ "peers": peers })).map_err(|error| error.to_string())?;
    fs::write(peers_file(config), text).map_err(|error| error.to_string())
}

/// Adds a PC by hand (kept once); the answer is the new list.
pub fn add_peer(config: &Path, text: &str) -> Result<Vec<String>, String> {
    let peer = parse_peer(text)?;
    let mut peers = load_peers(config);
    if !peers.iter().any(|known| known.eq_ignore_ascii_case(&peer)) {
        peers.push(peer);
        save_peers(config, &peers)?;
    }
    Ok(peers)
}

/// Removes a PC given by hand; the answer is the new list.
pub fn remove_peer(config: &Path, text: &str) -> Result<Vec<String>, String> {
    let mut peers = load_peers(config);
    peers.retain(|known| !known.eq_ignore_ascii_case(text.trim()));
    save_peers(config, &peers)?;
    Ok(peers)
}

/// What the game is given as named PCs: those of `GT4_NET_PEERS` in the launcher's own environment, then those of the
/// LAN tab.
pub fn named_peers(from_environment: Option<&str>, given: &[String]) -> Option<String> {
    let list: Vec<&str> = from_environment
        .unwrap_or("")
        .split([',', ' ', ';'])
        .filter(|item| !item.is_empty())
        .chain(given.iter().map(String::as_str))
        .collect();
    (!list.is_empty()).then(|| list.join(","))
}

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
    fn a_pc_by_hand_is_one_address_or_name_with_an_optional_port() {
        assert_eq!(parse_peer(" 10.70.0.3 ").as_deref(), Ok("10.70.0.3"));
        assert_eq!(parse_peer("26.12.0.9:31801").as_deref(), Ok("26.12.0.9:31801"));
        assert_eq!(parse_peer("desk-pc").as_deref(), Ok("desk-pc"));
        for wrong in ["", "10.0.0.1 10.0.0.2", "10.0.0.1,10.0.0.2", "pc:0", "pc:70000", "pc:", ":31800", "a/b", "pc!"] {
            assert!(parse_peer(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn pcs_by_hand_are_kept_once_in_order_and_go_after_the_environment() {
        let config = std::env::temp_dir().join(format!("gt4l-lan-peers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        assert!(load_peers(&config).is_empty());
        add_peer(&config, "10.70.0.3").unwrap();
        add_peer(&config, "desk:31801").unwrap();
        assert_eq!(add_peer(&config, "10.70.0.3").unwrap(), vec!["10.70.0.3".to_string(), "desk:31801".to_string()]);
        assert!(add_peer(&config, "two words").is_err());
        assert_eq!(remove_peer(&config, "10.70.0.3").unwrap(), vec!["desk:31801".to_string()]);
        assert_eq!(named_peers(Some("pc2"), &load_peers(&config)).as_deref(), Some("pc2,desk:31801"));
        assert_eq!(named_peers(None, &[]), None);
        fs::remove_dir_all(&config).unwrap();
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
