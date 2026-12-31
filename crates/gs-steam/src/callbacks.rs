//! What Steam's library reports, read from the bytes of each callback. The ids and layouts are
//! those of the public Steam headers.

const SERVERS_CONNECTED: i32 = 101;
const CONNECT_FAILURE: i32 = 102;
const DISCONNECTED: i32 = 103;
const POLICY: i32 = 115;
const APPROVE: i32 = 201;
const DENY: i32 = 202;
const KICK: i32 = 203;
/// k_EResultServiceUnavailable.
pub(crate) const SERVICE_UNAVAILABLE: i32 = 20;
/// The text of a refusal, `char m_rgchOptionalText[128]`.
const TEXT_LEN: usize = 128;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Callback {
    Connected,
    ConnectFailure(i32),
    Disconnected,
    Policy { secure: bool },
    Approve(u64),
    Deny { id: u64, reason: i32, text: String },
}

/// None for a callback that is not of interest, or shorter than its layout.
pub(crate) fn parse(id: i32, data: &[u8]) -> Option<Callback> {
    let int = |at: usize| {
        let bytes = data.get(at..at + 4)?.try_into().ok()?;
        Some(i32::from_le_bytes(bytes))
    };
    let long = |at: usize| {
        let bytes = data.get(at..at + 8)?.try_into().ok()?;
        Some(u64::from_le_bytes(bytes))
    };
    Some(match id {
        SERVERS_CONNECTED => Callback::Connected,
        CONNECT_FAILURE => Callback::ConnectFailure(int(0)?),
        DISCONNECTED => Callback::Disconnected,
        POLICY => Callback::Policy {
            secure: *data.first()? != 0,
        },
        APPROVE => Callback::Approve(long(0)?),
        DENY => {
            let rest = data.get(12..).unwrap_or(&[]);
            let rest = &rest[..rest.len().min(TEXT_LEN)];
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            Callback::Deny {
                id: long(0)?,
                reason: int(8)?,
                text: gs_proto::text::decode(&rest[..end]).into_owned(),
            }
        }
        KICK => Callback::Deny {
            id: long(0)?,
            reason: int(8)?,
            text: String::new(),
        },
        _ => return None,
    })
}

/// What a player reads who is dropped for `reason` (EDenyReason). None for a reason that
/// drops nobody.
pub(crate) fn deny_text(reason: i32, text: &str) -> Option<String> {
    let fixed = match reason {
        1 => "Client version incompatible with server. \nPlease exit and restart",
        3 => "No Steam logon\n",
        6 => "This Steam account is being used in another location\n",
        4 => "This Steam account does not own this game. \nPlease login to the correct Steam account.",
        5 => "VAC banned from secure server\n",
        8 if !text.is_empty() => return Some(text.to_string()),
        9 => "You are running an external tool that is incompatible with Secure servers.",
        10 => "Memory corruption detected.",
        11 => "You are running software that is not compatible with Secure servers.",
        12 => "Steam connection lost\n",
        13 => "Unable to connect to Steam\n",
        14 => "Client timed out while answering challenge.\n---> Please make sure that you have opened the appropriate ports on any firewall you are connected behind.\n---> See http://support.steampowered.com for help with firewall configuration.",
        // SteamValidationStalled: only a LAN server acts on it.
        15 => return None,
        _ => "Client dropped by server",
    };
    Some(fixed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_and_cut_off_callbacks_are_read_without_harm() {
        let mut seed = 0x1234_5678_u64;
        let mut data = [0u8; 200];
        for round in 0..20_000 {
            for byte in &mut data {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                *byte = (seed >> 56) as u8;
            }
            let id = [101, 102, 103, 115, 201, 202, 203, 7][round % 8];
            let len = (seed % 200) as usize;
            if let Some(Callback::Deny { reason, text, .. }) = parse(id, &data[..len]) {
                assert!(text.len() <= 3 * TEXT_LEN);
                let _ = deny_text(reason, &text);
            }
        }
        assert_eq!(parse(APPROVE, &[0; 7]), None);
        assert_eq!(parse(DENY, &[0; 11]), None);
        assert_eq!(parse(POLICY, &[]), None);
    }
}
