//! TASK-148: the controller the player chose on the Controls page (the `controller` setting). The launcher's pad service
//! and the game (`GT4_PAD`, `native/pad_mapping.cpp`) read the same text and pick the same controller.

/// TASK-148: the `controller` setting before the launcher has stored a controller (a fresh install): the game reads
/// controller 1 (`active_pad`). The launcher never offers it: once a pad is connected it stores that pad instead
/// (`pad_service`), so the Controls page always shows a real controller.
pub const AUTO_CONTROLLER: &str = "auto";

/// TASK-148: the controller the player chose on the Controls page. Stored as `<guid>` or `<guid>/<serial>`: the GUID SDL3
/// gives the model (32 hex digits) and, when the controller reports one, its serial number, so one of two identical pads
/// can be told apart. The game gets the same text as `GT4_PAD` and picks the same controller (`native/pad_mapping.cpp`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadChoice {
    pub guid: String,
    pub serial: String,
}

impl PadChoice {
    /// `None` for `auto` and for any text that is not a choice.
    pub fn parse(value: &str) -> Option<PadChoice> {
        let (guid, serial) = match value.split_once('/') {
            Some((guid, serial)) => (guid, serial),
            None => (value, ""),
        };
        let guid_ok = guid.len() == 32 && guid.bytes().all(|byte| byte.is_ascii_hexdigit());
        let serial_ok = serial.len() <= 64 && serial.bytes().all(|byte| (0x21..0x7F).contains(&byte));
        (guid_ok && serial_ok).then(|| PadChoice { guid: guid.to_ascii_lowercase(), serial: serial.to_string() })
    }

    /// The stored text of a controller with this GUID and serial (an empty serial is left out).
    pub fn key(guid: &str, serial: &str) -> String {
        let serial: String = serial.chars().filter(|character| (0x21..0x7F).contains(&(*character as u32))).take(64).collect();
        if serial.is_empty() {
            guid.to_ascii_lowercase()
        } else {
            format!("{}/{serial}", guid.to_ascii_lowercase())
        }
    }
}

/// `auto` (nothing stored yet) or a well-formed choice.
pub fn is_controller_setting(value: &str) -> bool {
    value == AUTO_CONTROLLER || PadChoice::parse(value).is_some()
}

/// Fork (split screen): one connected controller as the Controls page shows it: its stored text and the player it is now
/// (`gt4l_platform::pad::players`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    pub key: String,
    pub player: Option<u8>,
}

/// Fork (split screen): the `controller` and `controller_2` values that make `pads[target]` player `player` (1 or 2).
/// What the other player had moves: the controller player 1 leaves goes to player 2 when it was player 2's; player 2's
/// controller becomes player 1's when player 1's own is moved to player 2, or else another connected one. Both values
/// name connected controllers afterwards (an automatic player 2 is stored as it is now). `Err` when player 1 would be left
/// without a controller (a single one connected).
pub fn assign(pads: &[Seat], target: usize, player: u8) -> Result<(String, String), &'static str> {
    let chosen = pads.get(target).ok_or("that controller is not connected")?;
    let seat = |wanted: u8| pads.iter().find(|pad| pad.player == Some(wanted)).map(|pad| pad.key.clone());
    let (one, two) = (seat(1), seat(2));
    match player {
        1 => {
            let second = match chosen.player {
                Some(2) => one,
                _ => two,
            };
            Ok((chosen.key.clone(), second.unwrap_or_else(|| AUTO_CONTROLLER.to_string())))
        }
        2 => {
            let first = match chosen.player {
                Some(1) => two
                    .or_else(|| pads.iter().enumerate().find(|(index, _)| *index != target).map(|(_, pad)| pad.key.clone()))
                    .ok_or("connect another controller for player 1 first")?,
                _ => one.ok_or("connect another controller for player 1 first")?,
            };
            Ok((first, chosen.key.clone()))
        }
        _ => Err("there are two players"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XBOX: &str = "030000005e0400008e02000014010000";
    const DUALSENSE: &str = "050000004c050000e60c000000810000";

    #[test]
    fn a_choice_is_a_guid_and_an_optional_serial() {
        assert_eq!(PadChoice::parse("auto"), None);
        assert_eq!(PadChoice::parse("not a guid"), None);
        assert_eq!(PadChoice::parse(&XBOX[..31]), None, "a GUID is 32 hex digits");
        assert_eq!(PadChoice::parse(XBOX), Some(PadChoice { guid: XBOX.into(), serial: String::new() }));
        let with_serial = PadChoice::parse(&format!("{DUALSENSE}/a0:ab:51:12:34:56")).unwrap();
        assert_eq!(with_serial.serial, "a0:ab:51:12:34:56");
        assert_eq!(PadChoice::key(&DUALSENSE.to_ascii_uppercase(), "a0:ab:51:12:34:56"), format!("{DUALSENSE}/a0:ab:51:12:34:56"));
        assert_eq!(PadChoice::key(XBOX, ""), XBOX);
        assert!(is_controller_setting("auto") && is_controller_setting(XBOX) && !is_controller_setting(""));
    }

    #[test]
    fn assigning_a_player_moves_the_other_one() {
        let seat = |key: &str, player: Option<u8>| Seat { key: key.to_string(), player };
        let (a, b, c) = (XBOX, DUALSENSE, "03000000d620000011a7000000000000");
        let pads = [seat(a, Some(1)), seat(b, Some(2)), seat(c, None)];
        assert_eq!(assign(&pads, 1, 1), Ok((b.to_string(), a.to_string())), "player 2's pad to player 1: they swap");
        assert_eq!(assign(&pads, 0, 2), Ok((b.to_string(), a.to_string())), "player 1's pad to player 2: they swap");
        assert_eq!(assign(&pads, 2, 1), Ok((c.to_string(), b.to_string())), "a third pad to player 1: player 2 stays");
        assert_eq!(assign(&pads, 2, 2), Ok((a.to_string(), c.to_string())), "a third pad to player 2: player 1 stays");
        assert_eq!(assign(&pads, 0, 1), Ok((a.to_string(), b.to_string())), "already player 1: the automatic player 2 is stored");
        let alone = [seat(a, Some(1))];
        assert!(assign(&alone, 0, 2).is_err(), "player 1 cannot be left without a controller");
        assert_eq!(assign(&alone, 0, 1), Ok((a.to_string(), AUTO_CONTROLLER.to_string())));
        let no_second = [seat(a, Some(1)), seat(b, None)];
        assert_eq!(assign(&no_second, 0, 2), Ok((b.to_string(), a.to_string())), "the other pad becomes player 1's");
        assert!(assign(&pads, 5, 1).is_err() && assign(&pads, 0, 3).is_err());
    }

}
