use std::fmt;

use crate::benchmark::MIN_EXECUTION_TIME;
use crate::metric::{Metric, MetricSelection};
use crate::outlier_detection::OutlierShift;
use crate::quantity::millisecond;

pub struct OutlierWarningOptions {
    pub warmup_in_use: bool,
    pub prepare_in_use: bool,
}

/// A list of all possible warnings
pub enum Warnings {
    FastExecutionTime,
    NonZeroExitCode,
    InitialRunOutlier(MetricSelection, f64, OutlierWarningOptions),
    Outliers(MetricSelection, OutlierShift, OutlierWarningOptions),
    /// Some runs' peak memory was no larger than hyperfine's own.
    UnreliablePeakMemory {
        flagged: usize,
        runs: usize,
    },
    /// The host's resident memory counters are coarse.
    ApproximateResidentMemory {
        cpus: usize,
        pages: usize,
    },
}

impl fmt::Display for Warnings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Warnings::FastExecutionTime => write!(
                f,
                "Command took less than {} ms to complete. Note that the wall-clock measurements might be \
                inaccurate because hyperfine can not calibrate the shell startup time much \
                more precise than this limit. You can try to use the `-N`/`--shell=none` \
                option to disable the shell completely.",
                MIN_EXECUTION_TIME.get::<millisecond>()
            ),
            Warnings::NonZeroExitCode => write!(f, "Ignoring non-zero exit code."),
            Warnings::InitialRunOutlier(selection, value, _) if selection.metric != Metric::TimeWallClock => write!(
                f,
                "The first benchmarking run for this command had an unusually high value for the primary '{}' metric ({}) compared with the rest.",
                selection.metric.name(),
                selection.format(value),
            ),
            Warnings::InitialRunOutlier(selection, value, ref options) => write!(
                f,
                "The first benchmarking run for this command was significantly slower than the \
                 rest ({time}). This could be caused by (filesystem) caches that were not filled until \
                 after the first run. {hints}",
                time=selection.format(value),
                hints=match (options.warmup_in_use, options.prepare_in_use) {
                    (true, true) => "You are already using both the '--warmup' option as well \
                    as the '--prepare' option. Consider re-running the benchmark on a quiet system. \
                    Maybe it was a random outlier. Alternatively, consider increasing the warmup \
                    count.",
                    (true, false) => "You are already using the '--warmup' option which helps \
                    to fill these caches before the actual benchmark. You can either try to \
                    increase the warmup count further or re-run this benchmark on a quiet system \
                    in case it was a random outlier. Alternatively, consider using the '--prepare' \
                    option to clear the caches before each timing run.",
                    (false, true) => "You are already using the '--prepare' option which can \
                    be used to clear caches. If you did not use a cache-clearing command with \
                    '--prepare', you can either try that or consider using the '--warmup' option \
                    to fill those caches before the actual benchmark.",
                    (false, false) => "You should consider using the '--warmup' option to fill \
                    those caches before the actual benchmark. Alternatively, use the '--prepare' \
                    option to clear the caches before each timing run."
                }
            ),
            Warnings::UnreliablePeakMemory { flagged, runs } => write!(
                f,
                "{flagged} of {runs} runs had a peak memory at or below hyperfine's own. Linux \
                 can't measure peaks this small reliably: such a value may include memory from \
                 before the command's exec, or come from approximate accounting."
            ),
            Warnings::ApproximateResidentMemory { cpus, pages } => write!(
                f,
                "On this host ({cpus} CPUs), Linux tracks resident memory in counters that \
                 each CPU updates in batches of up to {pages} pages, so peak memory is \
                 approximate and small peaks can read as 0."
            ),
            Warnings::Outliers(selection, shift, ref options) => {
                write!(
                    f,
                    "{} of {} runs were statistical outliers; they {} the mean",
                    shift.count,
                    shift.total,
                    if shift.mean > shift.inlier_mean {
                        "raise"
                    } else {
                        "lower"
                    },
                )?;
                if selection.metric != Metric::TimeWallClock {
                    write!(f, " of the primary '{}' metric", selection.metric.name())?;
                }
                if shift.inlier_mean == 0.0 {
                    let format =
                        selection.row_format(selection.display_unit(shift.mean), shift.mean);
                    write!(
                        f,
                        " from {} to {}.",
                        format.with_unit(shift.inlier_mean),
                        format.with_unit(shift.mean)
                    )?;
                } else {
                    let percent = 100.0 * (shift.mean / shift.inlier_mean - 1.0).abs();
                    write!(f, " by {percent:.0}%.")?;
                }
                write!(
                    f,
                    " Consider re-running this benchmark on a quiet system without any \
                     interferences from other programs.{}",
                    if options.warmup_in_use && options.prepare_in_use {
                        ""
                    } else {
                        " It might help to use the '--warmup' or '--prepare' options."
                    }
                )
            }
        }
    }
}

/// Tests for warning texts.
#[cfg(test)]
mod tests {
    use super::*;

    /// Outlier warnings state the shift relatively, or absolutely from zero.
    #[test]
    fn outlier_warnings_describe_the_shift() {
        let options = || OutlierWarningOptions {
            warmup_in_use: true,
            prepare_in_use: true,
        };
        let wall_clock = MetricSelection::default();
        let shift = OutlierShift {
            count: 5,
            total: 30,
            inlier_mean: 0.01,
            mean: 0.0213,
        };
        assert_eq!(
            Warnings::Outliers(wall_clock, shift, options()).to_string(),
            "5 of 30 runs were statistical outliers; they raise the mean by 113%. Consider \
             re-running this benchmark on a quiet system without any interferences from other \
             programs."
        );

        let instructions = MetricSelection::parse_list("instructions").unwrap()[0];
        let shift = OutlierShift {
            count: 1,
            total: 5,
            inlier_mean: 0.0,
            mean: 0.2,
        };
        let text = Warnings::Outliers(
            instructions,
            shift,
            OutlierWarningOptions {
                warmup_in_use: false,
                prepare_in_use: false,
            },
        )
        .to_string();
        assert!(
            text.starts_with(
                "1 of 5 runs were statistical outliers; they raise the mean of the primary \
                 'instructions' metric from 0.0000 to 0.2000."
            ),
            "{}",
            text
        );
        assert!(text.ends_with("It might help to use the '--warmup' or '--prepare' options."));
    }

    /// Memory warnings count the affected runs but make no claim about the
    /// direction of the error.
    #[test]
    fn memory_warnings_explain_linux_accounting() {
        assert_eq!(
            Warnings::UnreliablePeakMemory {
                flagged: 2,
                runs: 10
            }
            .to_string(),
            "2 of 10 runs had a peak memory at or below hyperfine's own. Linux can't measure \
             peaks this small reliably: such a value may include memory from before the \
             command's exec, or come from approximate accounting."
        );
        assert_eq!(
            Warnings::ApproximateResidentMemory {
                cpus: 384,
                pages: 768
            }
            .to_string(),
            "On this host (384 CPUs), Linux tracks resident memory in counters that each CPU \
             updates in batches of up to 768 pages, so peak memory is approximate and small \
             peaks can read as 0."
        );
    }
}
