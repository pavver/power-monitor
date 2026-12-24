//! The way back in without buttons: power the device off and on several
//! times in a row, each time within a few seconds of start-up, and it opens
//! its setup network instead of joining the saved one. Nothing is erased.

use std::time::Duration;

/// Quick start-ups in a row that open the setup network.
pub const QUICK_BOOTS_FOR_SETUP: u32 = 5;

/// How long the setup network then stays up with the saved network left
/// alone, unless a network is chosen on the page sooner.
pub const SETUP_ASKED_FOR: Duration = Duration::from_secs(30 * 60);
/// A start-up counts as quick until the device has run this long.
pub const QUICK_BOOT_MS: u64 = 10_000;

/// Why the chip started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Power was switched on: the only start a person makes on purpose.
    PowerOn,
    /// Brownout, crash, watchdog, or a restart the firmware asked for.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootAction {
    /// Store this count; it is cleared once the device has run long enough.
    Count(u32),
    /// Leave the count as it is.
    Keep,
    /// Open the setup network for `SETUP_ASKED_FOR`; the count starts over.
    OpenSetup,
}

/// Decides at start-up, given how many quick start-ups came right before.
pub fn on_boot(quick_boots_before: u32, start: Start) -> BootAction {
    if start != Start::PowerOn {
        return BootAction::Keep;
    }
    match quick_boots_before.saturating_add(1) {
        count if count >= QUICK_BOOTS_FOR_SETUP => BootAction::OpenSetup,
        count => BootAction::Count(count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_quick_start_ups() {
        assert_eq!(on_boot(0, Start::PowerOn), BootAction::Count(1));
        assert_eq!(on_boot(3, Start::PowerOn), BootAction::Count(4));
    }

    #[test]
    fn the_fifth_quick_start_up_opens_the_setup_network() {
        assert_eq!(on_boot(4, Start::PowerOn), BootAction::OpenSetup);
        assert_eq!(QUICK_BOOTS_FOR_SETUP, 5);
        assert_eq!(SETUP_ASKED_FOR, Duration::from_secs(1800));
    }

    #[test]
    fn a_stale_high_count_still_opens_it() {
        assert_eq!(on_boot(u32::MAX, Start::PowerOn), BootAction::OpenSetup);
    }

    #[test]
    fn restarts_without_a_power_cut_do_not_count() {
        // A weak supply resets the chip when the radio starts (brownout); a
        // loop of those must not wipe the settings. Neither do crashes or
        // restarts the firmware asks for.
        assert_eq!(
            on_boot(QUICK_BOOTS_FOR_SETUP - 1, Start::Other),
            BootAction::Keep
        );
        assert_eq!(on_boot(0, Start::Other), BootAction::Keep);
    }
}
