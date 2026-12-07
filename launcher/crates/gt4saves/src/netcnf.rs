//! Fork (online): a ready-made network configuration for LAN races, so a player never fills in the console's network
//! setup page.
//!
//! The games keep their network configurations in Sony's `BWNETCNF` folder on the memory card:
//! * `BWNETCNF`: the index, one line per file: `<kind>,1,<file>,<display name>` (kind 0 = a combination of an interface
//!   and a device, 1 = an interface, 2 = a device). The list on the game's network page shows the interface's name.
//! * `net000.cnf`: the combination, plain text.
//! * `ifc000.dat` and `dev000.dat`: the interface (DHCP) and the device (the Network Adaptor), stored encoded: each byte is
//!   inverted and rotated left by one bit. The scheme was read off a configuration the game wrote; it does not depend on
//!   the console.
//!
//! The folder is written here from text: no file of Sony's is copied. The game's own icon files (`icon.sys`,
//! `SYS_NET.ICO`) are left out; only the console's card browser shows them.

use crate::card::{CardError, DirEntry, Node, MODE_DIR_DEFAULT, MODE_FILE_DEFAULT};

/// The card folder of the network configurations.
pub const FOLDER: &str = "BWNETCNF";
/// The name the game's network page shows for the ready-made configuration.
pub const LAN_NAME: &str = "GT4Recomp LAN";

const HEADER: &str = "# <Sony Computer Entertainment Inc.>\n\n";

/// One byte as the network library stores it in an encoded file.
pub fn encode_byte(plain: u8) -> u8 {
    (!plain).rotate_left(1)
}

/// The plain byte of an encoded one.
pub fn decode_byte(stored: u8) -> u8 {
    !stored.rotate_right(1)
}

fn encoded(text: &str) -> Vec<u8> {
    text.bytes().map(encode_byte).collect()
}

/// The ready-made `BWNETCNF` folder: the Network Adaptor with DHCP, shown as [`LAN_NAME`]. `stamp` is the card time
/// (`crate::card_time_now()`) given to every entry.
pub fn lan_folder(stamp: [u8; 8]) -> Result<Node, CardError> {
    let index = format!(
        "0,1,net000.cnf,Combination1\n1,1,ifc000.dat,{LAN_NAME}\n2,1,dev000.dat,SCE/Ethernet (Network Adaptor)\n"
    );
    let combination = format!("{HEADER}interface \"ifc000.dat + dev000.dat\" \"ifc000.dat\" \"dev000.dat\"\n");
    let interface = format!("{HEADER}type nic\ndhcp\n");
    let device =
        format!("{HEADER}type nic\nvendor \"SCE\"\nproduct \"Ethernet (Network Adaptor)\"\nphy_config auto\n");
    let file = |name: &str, data: Vec<u8>| -> Result<Node, CardError> {
        Ok(Node::file(DirEntry::new(name, MODE_FILE_DEFAULT, stamp, stamp)?, data))
    };
    let children = vec![
        file(FOLDER, index.into_bytes())?,
        file("net000.cnf", combination.into_bytes())?,
        file("ifc000.dat", encoded(&interface))?,
        file("dev000.dat", encoded(&device))?,
    ];
    Ok(Node::dir(DirEntry::new(FOLDER, MODE_DIR_DEFAULT, stamp, stamp)?, children))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first bytes of an `ifc000.dat` the game wrote (GT4 v2.00, interface "DHCP").
    const WRITTEN_BY_THE_GAME: [u8; 16] =
        [0xB9, 0xBF, 0x87, 0x59, 0x21, 0x23, 0x0D, 0xBF, 0x79, 0x21, 0x25, 0x1F, 0x15, 0x17, 0x35, 0x1B];

    #[test]
    fn the_encoding_matches_a_file_the_game_wrote() {
        assert_eq!(encoded(&HEADER[..16]), WRITTEN_BY_THE_GAME);
        for byte in 0..=255u8 {
            assert_eq!(decode_byte(encode_byte(byte)), byte);
        }
    }

    #[test]
    fn the_folder_holds_the_index_and_three_files() {
        let folder = lan_folder([0; 8]).unwrap();
        assert_eq!(folder.name(), FOLDER);
        let names: Vec<String> = folder.children.iter().map(Node::name).collect();
        assert_eq!(names, ["BWNETCNF", "net000.cnf", "ifc000.dat", "dev000.dat"]);
        let index = String::from_utf8(folder.children[0].data.clone()).unwrap();
        assert!(index.contains("1,1,ifc000.dat,GT4Recomp LAN\n"));
        let interface: Vec<u8> = folder.children[2].data.iter().map(|&b| decode_byte(b)).collect();
        assert!(String::from_utf8(interface).unwrap().ends_with("type nic\ndhcp\n"));
    }
}
