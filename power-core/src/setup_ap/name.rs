//! The setup network's name and password, from the board's MAC: different
//! on each device, yet easy for an installer to tell. Printed on the case;
//! the panel's password starts as the same one on a fresh device.

/// The setup network's name and its password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupLogin {
    /// `pm_` and the MAC's last three bytes in hex, capitals: `pm_5A3C91`.
    pub ssid: String,
    /// The first character after `pm_`, eight times: `55555555`.
    pub password: String,
}

/// The setup login of the board with factory MAC `mac`.
pub fn setup_login(mac: [u8; 6]) -> SetupLogin {
    let id: String = mac[3..].iter().map(|byte| format!("{byte:02X}")).collect();
    login_of(&id)
}

impl SetupLogin {
    /// The login whose network is `ssid`, as a device reports it; `None`
    /// for anything but `pm_` and six hex capitals.
    pub fn from_ssid(ssid: &str) -> Option<Self> {
        let id = ssid.strip_prefix("pm_")?;
        let hex = |c: char| c.is_ascii_digit() || ('A'..='F').contains(&c);
        (id.len() == 6 && id.chars().all(hex)).then(|| login_of(id))
    }
}

/// The login of the six hex capitals `id`.
fn login_of(id: &str) -> SetupLogin {
    let first = id.chars().next().unwrap_or('0');
    SetupLogin {
        ssid: format!("pm_{id}"),
        password: first.to_string().repeat(8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_the_macs_last_three_bytes_and_the_password_its_first_character() {
        let login = setup_login([0x24, 0x6f, 0x28, 0x5a, 0x3c, 0x91]);
        assert_eq!(login.ssid, "pm_5A3C91");
        assert_eq!(login.password, "55555555");
        let login = setup_login([0x30, 0xae, 0xa4, 0x80, 0x1b, 0x07]);
        assert_eq!(login.ssid, "pm_801B07");
        assert_eq!(login.password, "88888888");
        let login = setup_login([0, 0, 0, 0xC0, 0x01, 0x02]);
        assert_eq!(login.ssid, "pm_C00102");
        assert_eq!(login.password, "CCCCCCCC");
    }

    #[test]
    fn a_reported_name_gives_back_its_login() {
        let login = setup_login([0x24, 0x6f, 0x28, 0x5a, 0x3c, 0x91]);
        assert_eq!(SetupLogin::from_ssid("pm_5A3C91"), Some(login));
        for bad in [
            "",
            "pm_",
            "pm_5a3c91",
            "pm_5A3C9",
            "pm_5A3C915",
            "xx_5A3C91",
            "pm_5A3G91",
        ] {
            assert_eq!(SetupLogin::from_ssid(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_password_is_long_enough_for_wpa2() {
        assert_eq!(setup_login([0; 6]).password.len(), 8);
    }
}
