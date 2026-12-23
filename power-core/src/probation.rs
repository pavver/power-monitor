//! A freshly updated image boots on probation: the bootloader rolls it back
//! unless it is confirmed. It is confirmed once it has shown it can still be
//! reached the way its owner reaches it — through the support server when
//! remote support is on, else on the home network, or by its setup access
//! point when it has no network saved. An image that cannot show
//! that within [`PROBATION_MS`] is given up, so a device far away comes back
//! on the image that worked rather than staying lost.

/// How long a new image has to show it can be reached.
pub const PROBATION_MS: u64 = 10 * 60 * 1000;

/// What the device can tell about itself while on probation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    /// A home network is saved: without one the device is reached through
    /// its setup access point.
    pub wifi_saved: bool,
    /// Remote support is on and has a server to call.
    pub remote_on: bool,
    /// On the home network now.
    pub linked: bool,
    /// The support server has answered since this start.
    pub server_reached: bool,
    /// The setup access point is open.
    pub setup_ap_up: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Confirm the image.
    Keep,
    /// Ask again later.
    Wait,
    /// Restart into the image that was there before.
    RollBack,
}

/// The verdict on an image `elapsed_ms` after it started.
pub fn verdict(health: Health, elapsed_ms: u64) -> Verdict {
    let proven = if !health.wifi_saved {
        health.setup_ap_up
    } else if health.remote_on {
        health.server_reached
    } else {
        health.linked
    };
    if proven {
        Verdict::Keep
    } else if elapsed_ms >= PROBATION_MS {
        Verdict::RollBack
    } else {
        Verdict::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_HOME: Health = Health {
        wifi_saved: true,
        remote_on: false,
        linked: true,
        server_reached: false,
        setup_ap_up: false,
    };

    #[test]
    fn with_remote_support_on_only_the_server_proves_it() {
        let remote = Health {
            remote_on: true,
            ..AT_HOME
        };
        assert_eq!(
            verdict(remote, 0),
            Verdict::Wait,
            "on the network is not enough"
        );
        assert_eq!(verdict(remote, PROBATION_MS - 1), Verdict::Wait);
        assert_eq!(verdict(remote, PROBATION_MS), Verdict::RollBack);
        let reached = Health {
            server_reached: true,
            ..remote
        };
        assert_eq!(verdict(reached, PROBATION_MS + 1), Verdict::Keep);
    }

    #[test]
    fn with_remote_support_off_the_home_network_proves_it() {
        assert_eq!(verdict(AT_HOME, 0), Verdict::Keep);
        let away = Health {
            linked: false,
            ..AT_HOME
        };
        assert_eq!(verdict(away, PROBATION_MS - 1), Verdict::Wait);
        assert_eq!(verdict(away, PROBATION_MS), Verdict::RollBack);
    }

    #[test]
    fn without_a_saved_network_the_setup_access_point_proves_it() {
        let unset = Health {
            wifi_saved: false,
            remote_on: true,
            linked: false,
            server_reached: false,
            setup_ap_up: false,
        };
        assert_eq!(verdict(unset, 0), Verdict::Wait);
        assert_eq!(verdict(unset, PROBATION_MS), Verdict::RollBack);
        let open = Health {
            setup_ap_up: true,
            ..unset
        };
        assert_eq!(verdict(open, PROBATION_MS), Verdict::Keep);
    }

    #[test]
    fn a_new_image_has_ten_minutes_to_show_it_can_be_reached() {
        let away = Health {
            linked: false,
            ..AT_HOME
        };
        assert_eq!(verdict(away, 10 * 60 * 1000 - 1), Verdict::Wait);
        assert_eq!(verdict(away, 10 * 60 * 1000), Verdict::RollBack);
    }
}
