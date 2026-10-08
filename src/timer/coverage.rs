//! Checking that hardware counters counted all of a command's CPU time.

/// The fraction of a command's CPU time that its counters must cover for a
/// count to be reported. Incomplete counts are rejected rather than scaled,
/// because the uncounted time can behave differently from the counted time.
/// This is a threshold on coverage, not a bound on a count's error.
const MIN_COVERAGE: f64 = 0.999;

/// How much of a command's CPU time a counter counted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Coverage {
    /// The counter counted at least `MIN_COVERAGE` of the CPU time.
    Complete,
    /// The counter counted only this fraction of the CPU time.
    Partial(f64),
    /// The CPU time is unknown or zero, so coverage can't be checked.
    Unknown,
}

impl Coverage {
    /// Compare the CPU time during which a counter counted with the command's
    /// total CPU time, both in the same unit.
    pub fn of(counted: f64, total: f64) -> Self {
        if total.is_nan() || total <= 0.0 {
            return Self::Unknown;
        }
        let fraction = counted / total;
        if fraction >= MIN_COVERAGE {
            Self::Complete
        } else {
            Self::Partial(fraction)
        }
    }
}

/// Format a fraction as a percentage, rounded down to tenths so that rejected
/// coverage never reads as complete.
pub fn percent(fraction: f64) -> String {
    let tenths = (fraction * 1000.0).floor();
    if tenths % 10.0 == 0.0 {
        format!("{:.0}%", tenths / 10.0)
    } else {
        format!("{:.1}%", tenths / 10.0)
    }
}

/// Tests for the coverage threshold and its formatting.
#[cfg(test)]
mod tests {
    use super::*;

    /// Coverage is complete from 99.9% and unknown without CPU time.
    #[test]
    fn coverage_requires_nearly_all_cpu_time() {
        assert_eq!(Coverage::of(1000.0, 1000.0), Coverage::Complete);
        assert_eq!(Coverage::of(999.0, 1000.0), Coverage::Complete);
        // Sums of per-PMU times can slightly exceed the reference.
        assert_eq!(Coverage::of(1001.0, 1000.0), Coverage::Complete);
        assert_eq!(Coverage::of(998.0, 1000.0), Coverage::Partial(0.998));
        assert_eq!(Coverage::of(0.0, 1000.0), Coverage::Partial(0.0));
        assert_eq!(Coverage::of(0.0, 0.0), Coverage::Unknown);
        assert_eq!(Coverage::of(5.0, 0.0), Coverage::Unknown);
    }

    /// Percentages never round up to a complete-looking value.
    #[test]
    fn percentages_round_down() {
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.5), "50%");
        assert_eq!(percent(0.43219), "43.2%");
        assert_eq!(percent(0.99899), "99.8%");
        assert_eq!(percent(0.29), "29%");
    }
}
