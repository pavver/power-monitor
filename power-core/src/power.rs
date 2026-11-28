//! Mains presence detection from an unfiltered optocoupler.
//!
//! With 220 V present the optocoupler pulls the pin low on every mains half-wave
//! (50 Hz pulses); with no voltage the pin stays high. The firmware samples the
//! pin once per millisecond and hands each window's count of low samples here.

/// Whether mains voltage is on the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerState {
    Present,
    Absent,
}

impl PowerState {
    /// How the state is kept across a restart.
    pub fn to_stored(self) -> u8 {
        match self {
            Self::Present => 1,
            Self::Absent => 0,
        }
    }

    pub fn from_stored(stored: u8) -> Option<Self> {
        match stored {
            1 => Some(Self::Present),
            0 => Some(Self::Absent),
            _ => None,
        }
    }
}

/// A mains input: right after the meter, or the second one, wired where the
/// user wants to know of voltage (past the main breaker, an RCD, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Mains,
    Mains2,
}

impl Line {
    /// Its template variable.
    pub fn name(self) -> &'static str {
        match self {
            Self::Mains => "mains",
            Self::Mains2 => "mains2",
        }
    }
}

/// Low samples a window needs to count as "pulses seen". A 100 ms window at
/// 50 Hz holds at least five pulses of several ms each, so 3 rejects single
/// spikes of noise while keeping a wide margin.
pub const MIN_LOW_SAMPLES: u32 = 3;

pub fn classify_window(low_samples: u32) -> PowerState {
    if low_samples >= MIN_LOW_SAMPLES {
        PowerState::Present
    } else {
        PowerState::Absent
    }
}

/// A confirmed state, emitted once at start-up and then on every change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerEvent {
    pub state: PowerState,
    /// Monotonic time of the first window that showed the new state.
    pub at_ms: u64,
    pub before: Before,
}

impl PowerEvent {
    /// When the new state began, if the device saw it begin.
    pub fn began_ms(&self) -> Option<u64> {
        (self.before != Before::StartUp).then_some(self.at_ms)
    }
}

/// What came before an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before {
    /// Nothing: this is the state found at start-up.
    StartUp,
    /// A state whose beginning nobody saw: found at start-up, or after a
    /// planned restart.
    Unmeasured,
    /// A state that began and ended while the device ran, this long.
    Lasted(u64),
}

/// Turns noisy per-window readings into confirmed state changes.
pub struct Detector {
    confirm_windows: u32,
    /// The confirmed state and when it began (`None` if before start-up).
    stable: Option<(PowerState, Option<u64>)>,
    /// A run of windows that disagree with `stable`.
    streak: Option<Streak>,
}

#[derive(Clone, Copy)]
struct Streak {
    state: PowerState,
    started_ms: u64,
    windows: u32,
}

impl Detector {
    /// `confirm_windows` consecutive agreeing windows confirm a state.
    pub fn new(confirm_windows: u32) -> Self {
        Self { confirm_windows, stable: None, streak: None }
    }

    /// Goes on watching from `state`, seen before a planned restart: only a
    /// change is reported, and how long the state before it lasted is unknown.
    pub fn resume(confirm_windows: u32, state: PowerState) -> Self {
        Self { stable: Some((state, None)), ..Self::new(confirm_windows) }
    }

    pub fn observe(&mut self, window: PowerState, now_ms: u64) -> Option<PowerEvent> {
        if self.state() == Some(window) {
            self.streak = None;
            return None;
        }
        let streak = self.extend_streak(window, now_ms);
        if streak.windows < self.confirm_windows {
            return None;
        }
        Some(self.confirm(window, streak.started_ms))
    }

    /// The confirmed state, if any yet.
    pub fn state(&self) -> Option<PowerState> {
        self.stable.map(|(state, _)| state)
    }

    /// Takes `state` as confirmed from `at_ms`, as another input decided;
    /// the event if that is a change.
    pub fn settle(&mut self, state: PowerState, at_ms: u64) -> Option<PowerEvent> {
        self.streak = None;
        (self.state() != Some(state)).then(|| self.confirm(state, at_ms))
    }

    /// Drops the windows counted towards a change: they do not count.
    pub fn hold(&mut self) {
        self.streak = None;
    }

    fn confirm(&mut self, state: PowerState, at_ms: u64) -> PowerEvent {
        let before = match self.stable {
            None => Before::StartUp,
            Some((_, None)) => Before::Unmeasured,
            Some((_, Some(since))) => Before::Lasted(at_ms.saturating_sub(since)),
        };
        let event = PowerEvent { state, at_ms, before };
        self.stable = Some((state, event.began_ms()));
        self.streak = None;
        event
    }

    fn extend_streak(&mut self, window: PowerState, now_ms: u64) -> Streak {
        let streak = self
            .streak
            .take()
            .filter(|s| s.state == window)
            .unwrap_or(Streak { state: window, started_ms: now_ms, windows: 0 });
        *self.streak.insert(Streak { windows: streak.windows + 1, ..streak })
    }
}

/// What an input has to tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Confirmed(PowerEvent),
    /// The second input was switched off: its state is no longer known.
    Off,
}

/// The state each line had before a planned restart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    pub mains: Option<PowerState>,
    pub mains2: Option<PowerState>,
}

/// Both inputs, confirmed together. Without mains the second input has no
/// voltage either, and the two filters never charge in exactly the same
/// window: confirmed apart, an outage would show for a moment as "mains on,
/// second input off". So the second input confirms a change of its own only
/// while the mains is on, and a mains change settles it in the same step.
/// It is watched only while switched on: an unwired pin reads as "no voltage".
pub struct Lines {
    confirm_windows: u32,
    mains: Detector,
    mains2: Option<Detector>,
}

impl Lines {
    /// `confirm_windows` agreeing windows confirm a state; `kept` was seen
    /// before a planned restart, so only a change from it is news.
    pub fn new(confirm_windows: u32, kept: Kept, mains2_enabled: bool) -> Self {
        let detector = |kept: Option<PowerState>| match kept {
            Some(state) => Detector::resume(confirm_windows, state),
            None => Detector::new(confirm_windows),
        };
        Self {
            confirm_windows,
            mains: detector(kept.mains),
            mains2: mains2_enabled.then(|| detector(kept.mains2)),
        }
    }

    /// One window of each pin: what changed, mains first.
    pub fn observe(&mut self, mains2_enabled: bool, windows: [PowerState; 2], now_ms: u64) -> Vec<(Line, Change)> {
        let [mains_window, mains2_window] = windows;
        let mains = self.mains.observe(mains_window, now_ms);
        let mains_now = match (self.mains.state(), mains_window) {
            (Some(PowerState::Present), PowerState::Present) => Some(PowerState::Present),
            (Some(PowerState::Absent), _) => Some(PowerState::Absent),
            // Mains on but this window says otherwise: perhaps an outage beginning.
            _ => None,
        };
        let mains2 = match self.switch_mains2(mains2_enabled) {
            Ok(Some(detector)) => step_mains2(detector, mains, mains_now, mains2_window, now_ms).map(Change::Confirmed),
            Ok(None) => None,
            Err(off) => Some(off),
        };
        let mains = mains.map(|event| (Line::Mains, Change::Confirmed(event)));
        mains.into_iter().chain(mains2.map(|change| (Line::Mains2, change))).collect()
    }

    /// The second input's detector while it is on; `Err(Change::Off)` the
    /// moment it is switched off.
    fn switch_mains2(&mut self, enabled: bool) -> Result<Option<&mut Detector>, Change> {
        match (self.mains2.is_some(), enabled) {
            (true, false) => {
                self.mains2 = None;
                Err(Change::Off)
            }
            (false, true) => Ok(Some(self.mains2.insert(Detector::new(self.confirm_windows)))),
            _ => Ok(self.mains2.as_mut()),
        }
    }
}

/// The second input's window: settled by a mains change, watched on its
/// own while the mains is on, without voltage while the mains is off (as
/// when switched on in an outage), held while the mains is uncertain.
fn step_mains2(
    detector: &mut Detector,
    mains: Option<PowerEvent>,
    mains_now: Option<PowerState>,
    window: PowerState,
    now_ms: u64,
) -> Option<PowerEvent> {
    match (mains, mains_now) {
        (Some(PowerEvent { state: PowerState::Present, at_ms, .. }), _) => detector.settle(window, at_ms),
        (Some(PowerEvent { state: PowerState::Absent, at_ms, .. }), _) => detector.settle(PowerState::Absent, at_ms),
        (None, Some(PowerState::Present)) => detector.observe(window, now_ms),
        (None, Some(PowerState::Absent)) => detector.settle(PowerState::Absent, now_ms),
        (None, None) => {
            detector.hold();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PowerState::*;

    /// Feeds `count` windows of `state`, 100 ms apart starting at `start_ms`,
    /// and returns every event emitted.
    fn feed(d: &mut Detector, state: PowerState, start_ms: u64, count: u64) -> Vec<PowerEvent> {
        (0..count)
            .filter_map(|i| d.observe(state, start_ms + i * 100))
            .collect()
    }

    #[test]
    fn window_with_enough_low_samples_means_present() {
        assert_eq!(classify_window(MIN_LOW_SAMPLES), Present);
        assert_eq!(classify_window(40), Present);
    }

    #[test]
    fn window_with_too_few_low_samples_means_absent() {
        assert_eq!(classify_window(0), Absent);
        assert_eq!(classify_window(MIN_LOW_SAMPLES - 1), Absent);
    }

    #[test]
    fn first_state_is_reported_once_confirmed() {
        let mut d = Detector::new(3);
        assert_eq!(feed(&mut d, Present, 0, 2), vec![]);
        assert_eq!(
            d.observe(Present, 200),
            Some(PowerEvent { state: Present, at_ms: 0, before: Before::StartUp })
        );
    }

    #[test]
    fn steady_state_is_reported_only_once() {
        let mut d = Detector::new(3);
        assert_eq!(feed(&mut d, Absent, 0, 50).len(), 1);
    }

    #[test]
    fn change_reports_how_long_the_previous_state_lasted() {
        let mut d = Detector::new(3);
        feed(&mut d, Present, 0, 10);
        feed(&mut d, Absent, 1_000, 3);
        let events = feed(&mut d, Present, 5_000, 3);
        assert_eq!(events, vec![PowerEvent { state: Present, at_ms: 5_000, before: Before::Lasted(4_000) }]);
    }

    #[test]
    fn state_found_at_start_up_has_no_known_length() {
        // Power may have been off long before the device was switched on.
        let mut d = Detector::new(3);
        feed(&mut d, Absent, 0, 10);
        let events = feed(&mut d, Present, 1_000, 3);
        assert_eq!(events, vec![PowerEvent { state: Present, at_ms: 1_000, before: Before::Unmeasured }]);
    }

    #[test]
    fn resumed_state_that_still_holds_is_not_reported_again() {
        // A planned restart is a pause in watching, not a new start.
        let mut d = Detector::resume(3, Present);
        assert_eq!(feed(&mut d, Present, 0, 50), vec![]);
    }

    #[test]
    fn change_during_a_planned_restart_is_reported_without_a_length() {
        let mut d = Detector::resume(3, Present);
        let events = feed(&mut d, Absent, 0, 3);
        assert_eq!(events, vec![PowerEvent { state: Absent, at_ms: 0, before: Before::Unmeasured }]);
    }

    #[test]
    fn state_survives_storage() {
        for state in [Present, Absent] {
            assert_eq!(PowerState::from_stored(state.to_stored()), Some(state));
        }
        assert_eq!(PowerState::from_stored(7), None);
    }

    #[test]
    fn short_blip_is_ignored() {
        let mut d = Detector::new(3);
        feed(&mut d, Present, 0, 5);
        assert_eq!(feed(&mut d, Absent, 500, 2), vec![]);
        assert_eq!(feed(&mut d, Present, 700, 5), vec![]);
    }

    #[test]
    fn interrupted_streak_starts_counting_again() {
        let mut d = Detector::new(3);
        feed(&mut d, Present, 0, 5);
        feed(&mut d, Absent, 500, 2);
        feed(&mut d, Present, 700, 1);
        assert_eq!(feed(&mut d, Absent, 800, 2), vec![]);
        assert_eq!(
            d.observe(Absent, 1_000),
            Some(PowerEvent { state: Absent, at_ms: 800, before: Before::Unmeasured })
        );
    }

    #[test]
    fn each_line_is_named_as_its_template_variable() {
        for line in [Line::Mains, Line::Mains2] {
            assert!(crate::texts::known(line.name()), "{}", line.name());
        }
        assert_ne!(Line::Mains.name(), Line::Mains2.name());
    }

    mod lines {
        use super::*;

        const ON: Kept = Kept { mains: None, mains2: None };

        /// Feeds `count` windows of `windows`, 100 ms apart from `start_ms`.
        fn feed(l: &mut Lines, enabled: bool, windows: [PowerState; 2], start_ms: u64, count: u64) -> Vec<(Line, Change)> {
            (0..count).flat_map(|i| l.observe(enabled, windows, start_ms + i * 100)).collect()
        }

        fn states(changes: &[(Line, Change)]) -> Vec<(Line, Option<PowerState>)> {
            changes
                .iter()
                .map(|&(line, change)| match change {
                    Change::Confirmed(event) => (line, Some(event.state)),
                    Change::Off => (line, None),
                })
                .collect()
        }

        #[test]
        fn both_are_found_together_at_start_up() {
            let mut l = Lines::new(3, ON, true);
            let changes = feed(&mut l, true, [Present, Absent], 0, 3);
            assert_eq!(states(&changes), vec![(Line::Mains, Some(Present)), (Line::Mains2, Some(Absent))]);
        }

        #[test]
        fn a_second_input_switched_off_is_not_watched() {
            let mut l = Lines::new(3, ON, false);
            assert_eq!(states(&feed(&mut l, false, [Present, Absent], 0, 50)), vec![(Line::Mains, Some(Present))]);
        }

        #[test]
        fn the_second_input_trips_on_its_own_while_mains_holds() {
            let mut l = Lines::new(3, ON, true);
            feed(&mut l, true, [Present, Present], 0, 5);
            let changes = feed(&mut l, true, [Present, Absent], 500, 3);
            assert_eq!(changes, vec![(Line::Mains2, Change::Confirmed(PowerEvent { state: Absent, at_ms: 500, before: Before::Unmeasured }))]);
        }

        #[test]
        fn an_outage_takes_both_in_the_same_step_even_if_the_second_input_falls_first() {
            // Its filter capacitor charged a window sooner: still no "breaker tripped" in between.
            let mut l = Lines::new(3, ON, true);
            feed(&mut l, true, [Present, Present], 0, 5);
            assert_eq!(feed(&mut l, true, [Present, Absent], 500, 2), vec![]);
            let changes = feed(&mut l, true, [Absent, Absent], 700, 3);
            assert_eq!(states(&changes), vec![(Line::Mains, Some(Absent)), (Line::Mains2, Some(Absent))]);
        }

        #[test]
        fn mains_back_brings_the_second_input_in_the_same_step() {
            let mut l = Lines::new(3, ON, true);
            feed(&mut l, true, [Absent, Absent], 0, 5);
            // The second input lags a window behind the mains.
            let mut changes = feed(&mut l, true, [Present, Absent], 500, 1);
            changes.extend(feed(&mut l, true, [Present, Present], 600, 2));
            assert_eq!(states(&changes), vec![(Line::Mains, Some(Present)), (Line::Mains2, Some(Present))]);
        }

        #[test]
        fn mains_back_with_the_breaker_still_off_says_so_at_once() {
            let mut l = Lines::new(3, ON, true);
            feed(&mut l, true, [Present, Absent], 0, 5);
            feed(&mut l, true, [Absent, Absent], 500, 5);
            let changes = feed(&mut l, true, [Present, Absent], 1_000, 3);
            assert_eq!(states(&changes), vec![(Line::Mains, Some(Present))]);
            assert_eq!(feed(&mut l, true, [Present, Absent], 1_300, 50), vec![]);
        }

        #[test]
        fn switched_on_in_an_outage_the_second_input_has_no_voltage_either() {
            let mut l = Lines::new(3, ON, false);
            feed(&mut l, false, [Absent, Absent], 0, 5);
            let changes = feed(&mut l, true, [Absent, Absent], 500, 1);
            assert_eq!(changes, vec![(Line::Mains2, Change::Confirmed(PowerEvent { state: Absent, at_ms: 500, before: Before::StartUp }))]);
        }

        #[test]
        fn switching_the_second_input_off_is_reported_once() {
            let mut l = Lines::new(3, ON, true);
            feed(&mut l, true, [Present, Present], 0, 5);
            assert_eq!(states(&feed(&mut l, false, [Present, Present], 500, 5)), vec![(Line::Mains2, None)]);
        }

        #[test]
        fn switched_on_again_the_second_input_starts_afresh() {
            let mut l = Lines::new(3, ON, true);
            feed(&mut l, true, [Present, Present], 0, 5);
            feed(&mut l, false, [Present, Present], 500, 1);
            let changes = feed(&mut l, true, [Present, Present], 600, 3);
            assert_eq!(changes, vec![(Line::Mains2, Change::Confirmed(PowerEvent { state: Present, at_ms: 600, before: Before::StartUp }))]);
        }

        #[test]
        fn after_a_planned_restart_only_a_change_is_reported() {
            let kept = Kept { mains: Some(Present), mains2: Some(Absent) };
            let mut l = Lines::new(3, kept, true);
            assert_eq!(feed(&mut l, true, [Present, Absent], 0, 50), vec![]);
        }

        #[test]
        fn a_state_kept_for_a_second_input_now_off_is_dropped() {
            let kept = Kept { mains: Some(Present), mains2: Some(Present) };
            let mut l = Lines::new(3, kept, false);
            let changes = feed(&mut l, true, [Present, Present], 0, 3);
            assert_eq!(changes, vec![(Line::Mains2, Change::Confirmed(PowerEvent { state: Present, at_ms: 0, before: Before::StartUp }))]);
        }
    }
}
