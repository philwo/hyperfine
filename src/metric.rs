//! Metric selection, descriptive statistics, and display units.

use anyhow::{bail, ensure, Result};

use crate::benchmark::measurement::{Measurement, Measurements};
use crate::quantity::statistics::{
    compare, max, mean, median, min, standard_deviation, Comparison, Moments,
};
use crate::quantity::{byte, ratio, second, Ratio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    TimeWallClock,
    TimeCpu,
    TimeUser,
    TimeSystem,
    MemoryPeakResident,
    CpuCycles,
    Instructions,
    CacheReferences,
    CacheMisses,
    BranchMisses,
}

impl Metric {
    pub const ALL: [Self; 10] = [
        Self::TimeWallClock,
        Self::TimeCpu,
        Self::TimeUser,
        Self::TimeSystem,
        Self::MemoryPeakResident,
        Self::CpuCycles,
        Self::Instructions,
        Self::CacheReferences,
        Self::CacheMisses,
        Self::BranchMisses,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::TimeWallClock => "time_wall_clock",
            Self::TimeCpu => "time_cpu",
            Self::TimeUser => "time_user",
            Self::TimeSystem => "time_system",
            Self::MemoryPeakResident => "memory_peak_resident",
            Self::CpuCycles => "cpu_cycles",
            Self::Instructions => "instructions",
            Self::CacheReferences => "cache_references",
            Self::CacheMisses => "cache_misses",
            Self::BranchMisses => "branch_misses",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TimeWallClock => "Wall Time",
            Self::TimeCpu => "CPU time",
            Self::TimeUser => "User time",
            Self::TimeSystem => "System time",
            Self::MemoryPeakResident => "Memory",
            Self::CpuCycles => "CPU cycles",
            Self::Instructions => "Instructions",
            Self::CacheReferences => "Cache references",
            Self::CacheMisses => "Cache misses",
            Self::BranchMisses => "Branch misses",
        }
    }

    /// Extract a value in canonical units: seconds, bytes, or counts.
    pub fn value(self, measurement: &Measurement) -> Option<f64> {
        let counters = &measurement.hardware_counters;
        match self {
            Self::TimeWallClock => Some(measurement.time_wall_clock.get::<second>()),
            Self::TimeCpu => Some(measurement.time_cpu.get::<second>()),
            Self::TimeUser => Some(measurement.time_user.get::<second>()),
            Self::TimeSystem => Some(measurement.time_system.get::<second>()),
            Self::MemoryPeakResident => measurement.memory_peak_resident.map(|v| v.get::<byte>()),
            Self::CpuCycles => counters.cpu_cycles.map(|v| v as f64),
            Self::Instructions => counters.instructions.map(|v| v as f64),
            Self::CacheReferences => counters.cache_references.map(|v| v as f64),
            Self::CacheMisses => counters.cache_misses.map(|v| v as f64),
            Self::BranchMisses => counters.branch_misses.map(|v| v as f64),
        }
    }

    pub fn is_time(self) -> bool {
        matches!(
            self,
            Self::TimeWallClock | Self::TimeCpu | Self::TimeUser | Self::TimeSystem
        )
    }

    pub fn is_counter(self) -> bool {
        !self.is_time() && self != Self::MemoryPeakResident
    }

    /// Reject known unsupported configurations before any commands execute.
    /// Availability that depends on permissions or hardware is checked after collection.
    pub fn ensure_available(self, shell: bool) -> Result<()> {
        if self.is_counter() {
            ensure!(
                !shell,
                "Metric '{}' is unavailable when a shell is enabled",
                self.name()
            );
            ensure!(
                cfg!(any(
                    target_os = "macos",
                    all(
                        target_os = "linux",
                        target_pointer_width = "64",
                        any(
                            target_arch = "aarch64",
                            target_arch = "x86_64",
                            target_arch = "riscv64",
                            target_arch = "powerpc64",
                            target_arch = "loongarch64"
                        )
                    )
                )),
                "Metric '{}' is unavailable on this platform",
                self.name()
            );
            ensure!(
                !cfg!(target_os = "macos") || matches!(self, Self::CpuCycles | Self::Instructions),
                "Metric '{}' is unavailable on macOS",
                self.name()
            );
        }
        ensure!(
            !cfg!(windows) || self != Self::MemoryPeakResident,
            "Metric '{}' is unavailable on Windows",
            self.name()
        );
        Ok(())
    }

    pub fn base_unit(self) -> Unit {
        if self.is_time() {
            Unit::new("s", 1.0)
        } else if self.is_counter() {
            Unit::new("count", 1.0)
        } else {
            Unit::new("B", 1.0)
        }
    }

    fn units(self) -> &'static [Unit] {
        if self.is_time() {
            TIME_UNITS
        } else if self.is_counter() {
            COUNT_UNITS
        } else {
            MEMORY_UNITS
        }
    }

    /// Require complete coverage so different metrics describe the same runs.
    pub fn summarize(self, measurements: &Measurements) -> Option<Stats> {
        let values = measurements
            .measurements
            .iter()
            .map(|measurement| self.value(measurement))
            .collect::<Option<Vec<_>>>()?;
        if values.is_empty() {
            return None;
        }
        Some(Stats {
            count: values.len(),
            mean: mean(values.iter().copied()),
            stddev: (values.len() > 1).then(|| {
                standard_deviation(values.iter().map(|&v| Ratio::new::<ratio>(v))).get::<ratio>()
            }),
            median: median(values.iter().copied()),
            min: min(values.iter().copied()),
            max: max(values.iter().copied()),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricSelection {
    pub metric: Metric,
    pub unit: Option<Unit>,
}

impl Default for MetricSelection {
    fn default() -> Self {
        Self {
            metric: Metric::TimeWallClock,
            unit: None,
        }
    }
}

impl MetricSelection {
    /// Parse an ordered, nonempty list of `METRIC[:UNIT]` selections.
    pub fn parse_list(input: &str) -> Result<Vec<Self>> {
        let mut selections = Vec::new();
        for item in input.split(',') {
            let (name, unit_name) = match item.split_once(':') {
                Some((name, unit)) => (name, Some(unit)),
                None => (item, None),
            };
            let metric = match Metric::ALL.iter().copied().find(|m| m.name() == name) {
                Some(metric) => metric,
                None => bail!(
                    "Unknown metric '{name}'. Expected one of: {}",
                    Metric::ALL.map(Metric::name).join(", ")
                ),
            };
            if selections
                .iter()
                .any(|selection: &Self| selection.metric == metric)
            {
                bail!("Metric '{name}' was selected more than once");
            }
            let unit = match unit_name {
                None => None,
                Some(unit_name) => {
                    // Accept an ASCII spelling for microseconds as well, and
                    // B for billions, which hyperfine 2.0 used instead of G.
                    let unit_name = match unit_name {
                        "us" => "µs",
                        "B" if metric.is_counter() => "G",
                        unit_name => unit_name,
                    };
                    match metric.units().iter().find(|unit| unit.symbol == unit_name) {
                        Some(unit) => Some(*unit),
                        None => bail!(
                            "Unit '{unit_name}' is not valid for metric '{name}'. Expected one of: {}",
                            metric.units().iter().map(|u| u.symbol).collect::<Vec<_>>().join(", ")
                        ),
                    }
                }
            };
            selections.push(Self { metric, unit });
        }
        Ok(selections)
    }

    pub fn display_unit(self, mean: f64) -> Unit {
        if let Some(unit) = self.unit {
            return unit;
        }
        if mean == 0.0 {
            return self.metric.base_unit();
        }
        let units = if self.metric == Metric::MemoryPeakResident {
            BINARY_MEMORY_UNITS
        } else {
            self.metric.units()
        };
        units
            .iter()
            .rev()
            .find(|unit| mean.abs() >= unit.scale)
            .copied()
            .unwrap_or(units[0])
    }

    /// CSV never automatically scales values.
    pub fn csv_unit(self) -> Unit {
        self.unit.unwrap_or_else(|| self.metric.base_unit())
    }

    /// Choose the decimals for a row of values with this mean, shown in
    /// `unit`. Counter rows show four significant digits of the mean, so
    /// that small differences between counts remain visible, with up to nine
    /// decimals for a unit much larger than the values. Times and memory keep
    /// fixed decimals.
    pub fn row_format(self, unit: Unit, mean: f64) -> RowFormat {
        if !self.metric.is_counter() {
            return RowFormat::of(unit);
        }
        let scaled = (mean / unit.scale).abs();
        let decimals = if scaled == 0.0 {
            0
        } else {
            (3.0 - scaled.log10().floor()).clamp(0.0, 9.0) as usize
        };
        RowFormat { unit, decimals }
    }

    /// Choose the unit and decimals for a row of the terminal report. An
    /// automatic unit follows the reference row, so that rows compare easily,
    /// unless a counter row would need more than three decimals in it. Then
    /// the row gets its own unit, which every terminal value shows anyway.
    pub fn report_format(self, reference_mean: Option<f64>, mean: f64) -> RowFormat {
        let scale_mean = reference_mean.filter(|&mean| mean != 0.0).unwrap_or(mean);
        let format = self.row_format(self.display_unit(scale_mean), mean);
        if self.unit.is_none() && format.decimals > 3 {
            self.row_format(self.display_unit(mean), mean)
        } else {
            format
        }
    }

    /// Format a single value with its unit, like a report row with this mean.
    pub fn format(self, value: f64) -> String {
        self.row_format(self.display_unit(value), value)
            .with_unit(value)
    }
}

/// How a row of values is shown: their unit and number of decimals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowFormat {
    pub unit: Unit,
    pub decimals: usize,
}

impl RowFormat {
    /// Show values in `unit` with its usual decimals: three for seconds, one
    /// otherwise.
    pub fn of(unit: Unit) -> Self {
        Self {
            unit,
            decimals: if unit.symbol == "s" { 3 } else { 1 },
        }
    }

    /// Format a value in canonical units as a number in this unit.
    pub fn value(self, value: f64) -> String {
        format!("{:.*}", self.decimals, value / self.unit.scale)
    }

    /// Format a value in canonical units as a number with the unit symbol,
    /// which unscaled counts omit.
    pub fn with_unit(self, value: f64) -> String {
        let value = self.value(value);
        if self.unit.symbol == "count" {
            value
        } else {
            format!("{value} {}", self.unit.symbol)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unit {
    pub symbol: &'static str,
    /// The number of canonical units in this unit (e.g. 1e9 for a billion).
    pub scale: f64,
}

impl Unit {
    const fn new(symbol: &'static str, scale: f64) -> Self {
        Self { symbol, scale }
    }

    /// Format a value in canonical units with this unit and its usual
    /// decimals.
    pub fn format(self, value: f64) -> String {
        RowFormat::of(self).with_unit(value)
    }

    /// Format a value in canonical units as a number in this unit with its
    /// usual decimals.
    pub fn format_value(self, value: f64) -> String {
        RowFormat::of(self).value(value)
    }
}

const TIME_UNITS: &[Unit] = &[
    Unit::new("ns", 1e-9),
    Unit::new("µs", 1e-6),
    Unit::new("ms", 1e-3),
    Unit::new("s", 1.0),
    Unit::new("min", 60.0),
    Unit::new("h", 3600.0),
];

const BINARY_MEMORY_UNITS: &[Unit] = &[
    Unit::new("B", 1.0),
    Unit::new("KiB", 1024.0),
    Unit::new("MiB", 1_048_576.0),
    Unit::new("GiB", 1_073_741_824.0),
    Unit::new("TiB", 1_099_511_627_776.0),
];

const MEMORY_UNITS: &[Unit] = &[
    Unit::new("B", 1.0),
    Unit::new("kB", 1e3),
    Unit::new("MB", 1e6),
    Unit::new("GB", 1e9),
    Unit::new("TB", 1e12),
    Unit::new("KiB", 1024.0),
    Unit::new("MiB", 1_048_576.0),
    Unit::new("GiB", 1_073_741_824.0),
    Unit::new("TiB", 1_099_511_627_776.0),
];

const COUNT_UNITS: &[Unit] = &[
    Unit::new("count", 1.0),
    Unit::new("k", 1e3),
    Unit::new("M", 1e6),
    Unit::new("G", 1e9),
];

#[derive(Debug, Clone, Copy)]
pub struct Stats {
    pub count: usize,
    pub mean: f64,
    pub stddev: Option<f64>,
    pub median: f64,
    pub min: f64,
    pub max: f64,
}

impl Stats {
    /// Compare this benchmark's mean with a reference benchmark's.
    pub fn change_from(&self, reference: &Self) -> Change {
        Change {
            reference_mean: reference.mean,
            mean: self.mean,
            comparison: compare(reference.moments(), self.moments()),
        }
    }

    /// Return this summary's sample moments for comparisons.
    fn moments(&self) -> Moments {
        Moments {
            count: self.count,
            mean: self.mean,
            stddev: self.stddev.unwrap_or(0.0),
        }
    }
}

/// The change of a metric's mean from a reference benchmark's mean, with its
/// uncertainty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    pub reference_mean: f64,
    pub mean: f64,
    /// The comparison of the two samples; `None` if either has a single run.
    pub comparison: Option<Comparison>,
}

impl Change {
    /// Whether the means differ at the 5% significance level. A change
    /// without an interval never does.
    pub fn is_significant(&self) -> bool {
        self.comparison
            .is_some_and(|comparison| comparison.is_significant())
    }

    /// Whether the change is shown relative to the reference mean, which
    /// requires that mean to be significantly above zero, or, without an
    /// interval, just positive.
    fn is_relative(&self) -> bool {
        match self.comparison {
            Some(comparison) => comparison.ratio.is_some(),
            None => self.reference_mean > 0.0,
        }
    }

    /// Format the change of the mean relative to the reference mean, with its
    /// 95% confidence interval, like `+19.9% [+19.5% … +20.3%]`. If the
    /// reference mean is zero or isn't significantly above zero, a percentage
    /// is meaningless, so show the difference as the row shows its values
    /// instead.
    pub fn format(&self, row: RowFormat) -> String {
        // Equal zero means have nothing to compare.
        if self.mean == 0.0 && self.reference_mean == 0.0 {
            return "0".to_owned();
        }
        if !self.is_relative() {
            return self.format_difference(row);
        }

        // Show as many decimals as the nearer bound's distance from the change
        // needs. Intervals that would round to zero, such as those of
        // deterministic counters, count as exact, and then the change's own
        // first significant digit decides.
        let percent = |quotient: f64| 100.0 * (quotient - 1.0);
        let change = percent(self.mean / self.reference_mean);
        let bounds = self
            .comparison
            .and_then(|comparison| comparison.ratio)
            .map(|(low, high)| (percent(low), percent(high)));
        let margin = bounds.and_then(|(low, high)| {
            [change - low, high - change]
                .iter()
                .copied()
                .filter(|&margin| margin >= 0.0005)
                .reduce(f64::min)
        });
        let decimals = match (margin, bounds) {
            (Some(margin), _) => significant_decimals(margin),
            (None, Some(_)) => significant_decimals(change.abs()),
            (None, None) => 1,
        };
        // Show the change, and its interval unless that counts as exact.
        let text = |value: f64| signed(format!("{value:+.decimals$}"));
        match (margin, bounds) {
            (Some(_), Some((low, high))) => {
                format!("{}% [{}% … {}%]", text(change), text(low), text(high))
            }
            _ => format!("{}%", text(change)),
        }
    }

    /// Format the difference of the means in the row's unit, with its 95%
    /// confidence interval unless that rounds to zero.
    fn format_difference(&self, row: RowFormat) -> String {
        // Format values like the row, with a sign and the unit unless it is a
        // count.
        let diff = self.mean - self.reference_mean;
        let unit = if row.unit.symbol == "count" {
            String::new()
        } else {
            format!(" {}", row.unit.symbol)
        };
        let value = |value: f64| {
            let text = row.value(value);
            signed(if value > 0.0 {
                format!("+{text}")
            } else {
                text
            })
        };

        // Show the difference, and its interval unless that rounds to zero.
        let half_width = self
            .comparison
            .map(|comparison| comparison.half_width)
            .filter(|&half_width| !is_zero(&row.value(half_width)));
        match half_width {
            Some(half_width) => format!(
                "{}{unit} [{}{unit} … {}{unit}]",
                value(diff),
                value(diff - half_width),
                value(diff + half_width)
            ),
            None => format!("{}{unit}", value(diff)),
        }
    }

    /// Format a significant change of at least 30% as a factor, like
    /// `(1.5x slower)`, and anything else as an empty string.
    pub fn format_factor(&self, metric: Metric) -> String {
        if self.is_significant()
            && self.is_relative()
            && (self.mean >= 1.3 * self.reference_mean || self.mean <= 0.7 * self.reference_mean)
        {
            let decrease = self.mean < self.reference_mean;
            let factor = if decrease {
                self.reference_mean / self.mean
            } else {
                self.mean / self.reference_mean
            };
            let direction = match (metric.is_time(), decrease) {
                (true, true) => "faster",
                (true, false) => "slower",
                (false, true) => "less",
                (false, false) => "more",
            };
            let factor = if factor.is_infinite() {
                "∞".to_owned()
            } else {
                format!("{factor:.1}")
            };
            format!("({factor}x {direction})")
        } else {
            String::new()
        }
    }
}

/// The interpretation of the change column, shown with every report and table
/// that has one, because exported tables are read without the README.
pub const CHANGE_LEGEND: &str = "Δ: change of the mean vs. the first command [95% CI]";

/// Return the number of decimals, from 1 to 3, that show the first significant
/// digit of a nonnegative value, or 1 for zero.
fn significant_decimals(value: f64) -> usize {
    if value == 0.0 {
        return 1;
    }
    (-value.log10().floor()).clamp(1.0, 3.0) as usize
}

/// Whether a formatted number shows only zeros.
fn is_zero(text: &str) -> bool {
    text.chars().all(|c| matches!(c, '0' | '.' | '+' | '-'))
}

/// Remove the sign from a formatted number that shows only zeros.
fn signed(text: String) -> String {
    if is_zero(&text) {
        text.trim_start_matches(['+', '-']).to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quantity::statistics::Moments;
    use crate::quantity::{Information, Time};

    /// Return the summary of a sample.
    fn stats(values: &[f64]) -> Stats {
        let moments = Moments::of(values);
        Stats {
            count: values.len(),
            mean: moments.mean,
            stddev: (values.len() > 1).then_some(moments.stddev),
            median: median(values.iter().copied()),
            min: min(values.iter().copied()),
            max: max(values.iter().copied()),
        }
    }

    /// Unscaled counts with one decimal.
    const COUNT: RowFormat = RowFormat {
        unit: Unit::new("count", 1.0),
        decimals: 1,
    };

    /// Large significant changes include factors, small or uncertain ones don't.
    #[test]
    fn large_significant_changes_include_factors() {
        // Constant runs make every difference significant.
        let reference = stats(&[100.0; 10]);
        for (mean, metric, expected) in [
            (130.0, Metric::TimeWallClock, "+30.0% (1.3x slower)"),
            (70.0, Metric::TimeCpu, "-30.0% (1.4x faster)"),
            (10.0, Metric::Instructions, "-90.0% (10.0x less)"),
            (1000.0, Metric::MemoryPeakResident, "+900.0% (10.0x more)"),
            (129.99, Metric::TimeWallClock, "+30.0%"),
            (70.01, Metric::Instructions, "-30.0%"),
            (100.0, Metric::Instructions, "0.0%"),
            (0.0, Metric::Instructions, "-100.0% (∞x less)"),
        ] {
            let change = stats(&[mean; 10]).change_from(&reference);
            let (percentage, factor) = expected
                .split_once(" (")
                .map_or((expected, String::new()), |(p, f)| (p, format!("({f}")));
            assert_eq!(change.format(COUNT), percentage);
            assert_eq!(change.format_factor(metric), factor);
            assert_eq!(change.is_significant(), mean != 100.0);
        }

        // A single run gives no interval, so its change is never significant.
        let change = stats(&[200.0]).change_from(&reference);
        assert_eq!(change.format(COUNT), "+100.0%");
        assert!(!change.is_significant());
        assert_eq!(change.format_factor(Metric::TimeWallClock), "");
    }

    /// Intervals account for the reference's noise, and swapping the commands
    /// inverts them.
    #[test]
    fn changes_show_fieller_intervals() {
        let a = stats(&[50.0, 50.0, 150.0, 150.0]);
        let b = stats(&[400.0; 4]);
        let forward = b.change_from(&a);
        let backward = a.change_from(&b);
        assert_eq!(forward.format(COUNT), "+300.0% [+108.5% … +4819.6%]");
        assert_eq!(backward.format(COUNT), "-75.0% [-98.0% … -52.0%]");
        assert!(forward.is_significant() && backward.is_significant());
        assert_eq!(
            forward.format_factor(Metric::TimeWallClock),
            "(4.0x slower)"
        );
        assert_eq!(
            backward.format_factor(Metric::TimeWallClock),
            "(4.0x faster)"
        );

        // Overlapping samples show their change without color or factor.
        let change =
            stats(&[90.0, 110.0, 95.0, 105.0]).change_from(&stats(&[100.0, 120.0, 105.0, 115.0]));
        assert_eq!(change.format(COUNT), "-9.1% [-22.0% … +5.7%]");
        assert!(!change.is_significant());
        assert_eq!(change.format_factor(Metric::TimeWallClock), "");

        // The example from the README: halving and doubling are the same
        // change.
        let summary = |mean: f64, stddev: f64| Stats {
            count: 10,
            mean,
            stddev: Some(stddev),
            median: mean,
            min: mean,
            max: mean,
        };
        let (slow, fast) = (summary(100.0, 20.0), summary(50.0, 4.0));
        assert_eq!(
            fast.change_from(&slow).format(COUNT),
            "-50.0% [-56.6% … -41.5%]"
        );
        assert_eq!(
            slow.change_from(&fast).format(COUNT),
            "+100.0% [+70.8% … +130.4%]"
        );

        // A mean can't drop by more than 100%.
        let change = stats(&[0.0, 0.0, 0.0, 30.0]).change_from(&stats(&[100.0; 4]));
        assert_eq!(change.format(COUNT), "-92.5% [-100.0% … -68.6%]");
        assert!(change.is_significant());
    }

    /// Decimals follow the interval's first significant digit, up to three.
    #[test]
    fn change_precision_follows_the_interval() {
        let summary = |mean: f64, stddev: f64| Stats {
            count: 30,
            mean,
            stddev: Some(stddev),
            median: mean,
            min: mean,
            max: mean,
        };
        let reference = summary(1_000_000.0, 200.0);
        assert_eq!(
            summary(1_000_300.0, 200.0)
                .change_from(&reference)
                .format(COUNT),
            "+0.03% [+0.02% … +0.04%]"
        );
        assert_eq!(
            summary(1_000_300.0, 20.0)
                .change_from(&reference)
                .format(COUNT),
            "+0.030% [+0.022% … +0.038%]"
        );
        assert_eq!(
            summary(1_200_000.0, 20_000.0)
                .change_from(&reference)
                .format(COUNT),
            "+20.0% [+19.3% … +20.7%]"
        );
    }

    /// Zero means and references that aren't significantly above zero show
    /// absolute changes, without a factor.
    #[test]
    fn changes_from_zero_means() {
        let microseconds = RowFormat::of(Unit::new("µs", 1e-6));
        let zero = stats(&[0.0, 0.0, 0.0]);
        let some = stats(&[1e-6, 2e-6, 3e-6]);

        // A zero reference shows the absolute difference with its interval.
        let change = some.change_from(&zero);
        assert_eq!(change.format(microseconds), "+2.0 µs [-0.5 µs … +4.5 µs]");
        assert!(!change.is_significant());
        assert_eq!(change.format_factor(Metric::TimeSystem), "");
        let change = stats(&[2.0, 2.0]).change_from(&stats(&[0.0, 0.0]));
        assert_eq!(change.format(COUNT), "+2.0");
        assert!(change.is_significant());

        // So does the other direction, because that reference isn't
        // significantly above zero.
        let change = zero.change_from(&some);
        assert_eq!(change.format(microseconds), "-2.0 µs [-4.5 µs … +0.5 µs]");
        assert!(!change.is_significant());

        // A significant change from such a reference has no factor, because
        // its ratio is unbounded.
        let change = stats(&[400.0; 4]).change_from(&stats(&[10.0, 190.0, 10.0, 190.0]));
        assert_eq!(change.format(COUNT), "+300.0 [+134.6 … +465.4]");
        assert!(change.is_significant());
        assert_eq!(change.format_factor(Metric::TimeWallClock), "");

        // Two zero means are equal.
        let change = zero.change_from(&zero);
        assert_eq!(change.format(microseconds), "0");
        assert!(!change.is_significant());
    }

    #[test]
    fn cpu_time_statistics_use_per_run_totals() {
        let measurements = Measurements::new(
            [(1.0, 3.0), (3.0, 1.0)]
                .iter()
                .map(|&(user, system)| Measurement {
                    time_cpu: Time::new::<second>(user + system),
                    time_user: Time::new::<second>(user),
                    time_system: Time::new::<second>(system),
                    ..Measurement::default()
                })
                .collect(),
        );
        let selection = MetricSelection::parse_list("time_cpu:ms").unwrap()[0];
        let stats = selection.metric.summarize(&measurements).unwrap();
        assert_eq!(selection.csv_unit().format(stats.mean), "4000.0 ms");
        // User and system time vary, but their per-run total is constant.
        assert_eq!(stats.stddev, Some(0.0));
        assert_eq!(stats.min, 4.0);
        assert_eq!(stats.max, 4.0);
        let json = serde_json::to_value(&measurements).unwrap();
        for sample in json["measurements"].as_array().unwrap() {
            assert_eq!(sample["time_cpu"]["value"], 4.0);
            assert_eq!(sample["time_cpu"]["unit"], "second");
        }
    }

    #[test]
    fn selection_units_and_validation() {
        let selections = MetricSelection::parse_list(
            "instructions:B,memory_peak_resident:B,time_wall_clock:ms,time_user:us",
        )
        .unwrap();
        assert_eq!(selections[0].csv_unit().scale, 1e9);
        assert_eq!(selections[1].csv_unit().scale, 1.0);
        assert_eq!(selections[2].csv_unit().format(0.125), "125.0 ms");
        assert_eq!(selections[3].csv_unit().symbol, "µs");

        let instructions = MetricSelection::parse_list("instructions").unwrap()[0];
        assert_eq!(instructions.csv_unit().symbol, "count");
        assert_eq!(instructions.format(143.2e9), "143.2 G");
        // hyperfine 2.0 called billions B.
        assert_eq!(selections[0].unit.unwrap().symbol, "G");
        assert_eq!(selections[1].unit.unwrap().symbol, "B");
        for invalid in [
            "",
            "unknown",
            "time_wall_clock,",
            "instructions,instructions:M",
            "instructions:MiB",
            "memory_peak_resident:ms",
            "time_wall_clock:",
        ] {
            assert!(MetricSelection::parse_list(invalid).is_err(), "{}", invalid);
        }
    }

    #[test]
    fn summaries_require_complete_samples() {
        let mut measurements = Measurements::new(vec![Measurement {
            memory_peak_resident: Some(Information::new::<byte>(10.0)),
            ..Measurement::default()
        }]);
        let single = Metric::MemoryPeakResident.summarize(&measurements).unwrap();
        assert_eq!(single.stddev, None);
        measurements.push(Measurement::default());
        assert!(Metric::MemoryPeakResident
            .summarize(&measurements)
            .is_none());
        measurements.measurements[1].memory_peak_resident = Some(Information::new::<byte>(30.0));
        let stats = Metric::MemoryPeakResident.summarize(&measurements).unwrap();
        assert_eq!(stats.mean, 20.0);
        let bytes = RowFormat::of(Unit::new("B", 1.0));
        assert_eq!(stats.change_from(&single).format(bytes), "+100.0%");
        assert_eq!(single.change_from(&stats).format(bytes), "-50.0%");
        assert_eq!(
            Stats {
                mean: 9.999,
                ..single
            }
            .change_from(&single)
            .format(bytes),
            "0.0%"
        );
        approx::assert_relative_eq!(stats.stddev.unwrap(), 200.0_f64.sqrt());
        let zero = Metric::TimeWallClock.summarize(&measurements).unwrap();
        assert_eq!(zero.change_from(&zero).format(bytes), "0");
    }

    /// Counter rows show four significant digits of the mean, in every unit.
    #[test]
    fn counter_rows_show_four_significant_digits() {
        let instructions = MetricSelection::parse_list("instructions").unwrap()[0];
        for (value, expected) in [
            (1_523.0, "1.523 k"),
            (15_230.0, "15.23 k"),
            (152_300.0, "152.3 k"),
            (1_523_000.0, "1.523 M"),
            (1.5e9, "1.500 G"),
            (999.0, "999.0"),
            (5.0, "5.000"),
            (0.0, "0"),
        ] {
            assert_eq!(instructions.format(value), expected);
        }

        // The mean's decimals apply to the whole row.
        let mega = instructions.row_format(Unit::new("M", 1e6), 1_523_000.0);
        assert_eq!(mega.value(2_000.0), "0.002");

        // Times and memory keep their decimals.
        let wall_clock = MetricSelection::default();
        assert_eq!(wall_clock.format(1.5234), "1.523 s");
        assert_eq!(wall_clock.format(0.0015234), "1.5 ms");
        let memory = MetricSelection::parse_list("memory_peak_resident").unwrap()[0];
        assert_eq!(memory.format(1_597_000.0), "1.5 MiB");
    }

    /// Terminal rows follow the reference row's automatic unit unless that
    /// would need more than three decimals; explicit units always apply.
    #[test]
    fn report_rows_fall_back_to_their_own_unit() {
        let instructions = MetricSelection::parse_list("instructions").unwrap()[0];
        let format = instructions.report_format(Some(1.5e9), 1.2e9);
        assert_eq!(format.with_unit(1.2e9), "1.200 G");
        let format = instructions.report_format(Some(1.5e9), 1_523.0);
        assert_eq!(format.with_unit(1_523.0), "1.523 k");
        let format = instructions.report_format(Some(1.5e9), 1.5e7);
        assert_eq!(format.with_unit(1.5e7), "15.00 M");
        let format = instructions.report_format(Some(0.0), 1_523.0);
        assert_eq!(format.with_unit(1_523.0), "1.523 k");

        // An explicit unit is honored with up to nine decimals.
        let giga = MetricSelection::parse_list("instructions:G").unwrap()[0];
        let format = giga.report_format(Some(1.5e9), 1_523.0);
        assert_eq!(format.with_unit(1_523.0), "0.000001523 G");
        assert_eq!(format.with_unit(2.0), "0.000000002 G");

        // A zero mean has no significant digits to show.
        let format = instructions.report_format(Some(1.5e9), 0.0);
        assert_eq!(format.with_unit(0.0), "0 G");

        // Times keep following the reference row's unit.
        let wall_clock = MetricSelection::default();
        assert_eq!(
            wall_clock.report_format(Some(1.0), 0.001).with_unit(0.001),
            "0.001 s"
        );
    }
}
