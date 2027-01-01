// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::time::Duration;

/// How strong the line of an alert is at rest (0 to 1).
pub const ALERT_LEVEL: f64 = 0.3;
/// It comes in this fast, and goes this fast once its alert is gone (TINT_FADE's 'aura', island.js).
pub const FADE_IN: Duration = Duration::from_millis(300);
pub const FADE_OUT: Duration = Duration::from_millis(500);
/// An alert done: its light this much brighter, settling over this long (PULSE_LEVEL, PULSE_MS).
pub const PULSE_LEVEL: f64 = 0.6;
pub const PULSE: Duration = Duration::from_millis(900);
/// An alert waiting: its light breathes down to this opacity and back, each way this long, this many times, then
/// holds still and bright (BREATH_OPACITY, BREATH_MS, BREATHS).
pub const BREATH_OPACITY: f64 = 140.0 / 255.0;
pub const BREATH: Duration = Duration::from_millis(1400);
pub const BREATHS: u32 = 4;

/// How far the light has come in, `since` it was lit: eased out over FADE_IN (TINT_FADE, ease-out-quad).
pub fn strength(since: Duration) -> f64 {
    let t = (since.as_secs_f64() / FADE_IN.as_secs_f64()).clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// The level of an alert's light `since` it was lit: a done one a moment brighter, settling (`pulseTint`).
pub fn level(since: Duration, pulses: bool) -> f64 {
    if !pulses || since >= PULSE {
        return ALERT_LEVEL;
    }
    let left = 1.0 - since.as_secs_f64() / PULSE.as_secs_f64();
    ALERT_LEVEL + PULSE_LEVEL * left * left
}

/// Whether the light still changes `since` it was lit (its fade in, a done one's pulse); a breath is the
/// compositor's alone.
pub fn moving(since: Duration, pulses: bool) -> bool {
    since < FADE_IN || (pulses && since < PULSE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_in_and_a_done_one_pulses() {
        assert_eq!(strength(Duration::ZERO), 0.0);
        assert_eq!(strength(FADE_IN), 1.0);
        assert!((level(Duration::ZERO, true) - 0.9).abs() < 1e-9);
        assert_eq!(level(Duration::ZERO, false), ALERT_LEVEL);
        assert_eq!(level(PULSE, true), ALERT_LEVEL);
        assert!(
            moving(Duration::from_millis(500), true) && !moving(Duration::from_millis(500), false)
        );
    }
}
