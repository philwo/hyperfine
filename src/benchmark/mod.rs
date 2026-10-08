pub mod benchmark_result;
pub mod executor;
pub mod measurement;
pub mod scheduler;

use std::cmp;
use std::io::{self, Write};
use std::time::Instant;

use crate::benchmark::benchmark_result::Parameter;
use crate::benchmark::executor::BenchmarkIteration;
use crate::benchmark::measurement::{Measurement, Measurements};
use crate::command::Command;
use crate::metric::Metric;
use crate::options::{CommandOutputPolicy, ExecutorKind, Options, OutputStyleOption};
use crate::outlier_detection::{outlier_shift, OUTLIER_THRESHOLD};
use crate::output::console_writeln;
use crate::output::progress_bar::{
    finish_initial_measurement, new_progress_bar, set_benchmark_header, start_initial_measurement,
};
use crate::output::report;
use crate::output::warnings::{OutlierWarningOptions, Warnings};
use crate::parameter::ParameterNameAndValue;
use crate::quantity::{self, const_time_from_seconds, Time, Zero};
use benchmark_result::BenchmarkResult;

use anyhow::{anyhow, bail, Result};
use colored::*;
use indicatif::ProgressBar;

use self::executor::Executor;

/// Threshold for warning about fast execution time
pub const MIN_EXECUTION_TIME: Time = const_time_from_seconds(0.005);

/// The benchmark of one command: its settings, derived once, and the
/// measurements so far. Drivers call its phases in order, sequentially or
/// interleaved with other commands, and own the progress bars that the phases
/// update.
pub struct Benchmark<'a> {
    number: usize,
    command: &'a Command<'a>,
    options: &'a Options,
    executor: &'a dyn Executor,
    output_policy: &'a CommandOutputPolicy,
    preparation_command: Option<Command<'a>>,
    conclusion_command: Option<Command<'a>>,
    /// The heading shown above progress bars while this command runs.
    progress_header: String,
    measurements: Measurements,
    /// The sum of the primary metric over all measured runs.
    primary_total: f64,
    all_succeeded: bool,
}

impl<'a> Benchmark<'a> {
    pub fn new(
        number: usize,
        command: &'a Command<'a>,
        options: &'a Options,
        executor: &'a dyn Executor,
    ) -> Self {
        // Pick this command's prepare and conclude commands, which can be
        // given once for all commands or once per command.
        let parametrized = |values: &'a Vec<String>| {
            let expression = if values.len() == 1 {
                &values[0]
            } else {
                &values[number]
            };
            Command::new_parametrized(None, expression, command.get_parameters().iter().cloned())
        };

        Benchmark {
            number,
            command,
            options,
            executor,
            output_policy: &options.command_output_policies[number],
            preparation_command: options.preparation_command.as_ref().map(parametrized),
            conclusion_command: options.conclusion_command.as_ref().map(parametrized),
            progress_header: format!(
                "{}: {}",
                format!("Benchmark {}", number + 1).bold(),
                command.get_name_with_unused_parameters().white().bold()
            ),
            measurements: Measurements::default(),
            primary_total: 0.0,
            all_succeeded: true,
        }
    }

    /// Run setup, cleanup, preparation, or conclusion commands
    fn run_intermediate_command(
        &self,
        command: &Command<'_>,
        kind: &'static str,
        output_policy: &CommandOutputPolicy,
        iteration: executor::BenchmarkIteration,
    ) -> Result<Measurement> {
        let command = command.clone().with_environment_from(self.command);
        self.executor
            .run_intermediate_command_and_measure(&command, iteration, output_policy)
            .map_err(|error| {
                let hint = if cfg!(windows) {
                    "Append ' || exit /b 0' to the command if this failure can be ignored."
                } else {
                    "Append ' || true' to the command if this failure can be ignored."
                };
                anyhow!("The {kind} command failed: {error:#} {hint}")
            })
    }

    /// Run the command specified by `--setup`.
    fn run_setup_command(
        &self,
        parameters: impl IntoIterator<Item = ParameterNameAndValue<'a>>,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        let command = self
            .options
            .setup_command
            .as_ref()
            .map(|setup_command| Command::new_parametrized(None, setup_command, parameters));

        Ok(command
            .map(|cmd| {
                self.run_intermediate_command(
                    &cmd,
                    "setup",
                    output_policy,
                    BenchmarkIteration::NonBenchmarkRun,
                )
            })
            .transpose()?
            .unwrap_or_default())
    }

    /// Run the command specified by `--cleanup`.
    fn run_cleanup_command(
        &self,
        parameters: impl IntoIterator<Item = ParameterNameAndValue<'a>>,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        let command = self
            .options
            .cleanup_command
            .as_ref()
            .map(|cleanup_command| Command::new_parametrized(None, cleanup_command, parameters));

        Ok(command
            .map(|cmd| {
                self.run_intermediate_command(
                    &cmd,
                    "cleanup",
                    output_policy,
                    BenchmarkIteration::NonBenchmarkRun,
                )
            })
            .transpose()?
            .unwrap_or_default())
    }

    /// Run the command specified by `--prepare`.
    fn run_preparation_command(
        &self,
        command: &Command<'_>,
        output_policy: &CommandOutputPolicy,
        iteration: executor::BenchmarkIteration,
    ) -> Result<Measurement> {
        self.run_intermediate_command(command, "preparation", output_policy, iteration)
    }

    /// Run the command specified by `--conclude`.
    fn run_conclusion_command(
        &self,
        command: &Command<'_>,
        output_policy: &CommandOutputPolicy,
        iteration: executor::BenchmarkIteration,
    ) -> Result<Measurement> {
        self.run_intermediate_command(command, "conclusion", output_policy, iteration)
    }

    /// Fail if a selected metric is missing from a run, naming the cause if
    /// known. The `all` preset skips such metrics instead.
    fn validate_measurement(&self, measurement: &Measurement) -> Result<()> {
        if self.options.skip_unavailable_metrics {
            return Ok(());
        }
        for selection in &self.options.metrics {
            if selection.metric.value(measurement).is_some() {
                continue;
            }
            let name = selection.metric.name();
            let command = self.command.get_command_line();
            match measurement
                .hardware_counters
                .unavailable_reason(selection.metric)
            {
                Some(reason) => bail!("Metric '{name}' is unavailable for '{command}': {reason}."),
                None => bail!(
                    "Metric '{name}' is unavailable for '{command}'. Check platform support \
                     and hardware-counter permissions."
                ),
            }
        }
        Ok(())
    }

    /// Run the preparation command for an iteration, if there is one.
    fn prepare(&self, iteration: BenchmarkIteration) -> Result<Option<Measurement>> {
        self.preparation_command
            .as_ref()
            .map(|cmd| self.run_preparation_command(cmd, self.output_policy, iteration))
            .transpose()
    }

    /// Run the conclusion command for an iteration, if there is one.
    fn conclude(&self, iteration: BenchmarkIteration) -> Result<Option<Measurement>> {
        self.conclusion_command
            .as_ref()
            .map(|cmd| self.run_conclusion_command(cmd, self.output_policy, iteration))
            .transpose()
    }

    /// Run the setup command, if there is one.
    fn setup(&self) -> Result<()> {
        self.run_setup_command(
            self.command.get_parameters().iter().cloned(),
            self.output_policy,
        )?;
        Ok(())
    }

    /// Run the cleanup command, if there is one.
    fn cleanup(&self) -> Result<()> {
        self.run_cleanup_command(
            self.command.get_parameters().iter().cloned(),
            self.output_policy,
        )?;
        Ok(())
    }

    /// Perform warmup run `i` between its preparation and conclusion.
    fn warmup(&self, i: u64, bar: Option<&ProgressBar>) -> Result<()> {
        let iteration = BenchmarkIteration::Warmup(i);
        self.prepare(iteration)?;
        self.executor
            .run_command_and_measure(self.command, iteration, None, self.output_policy)?;
        self.conclude(iteration)?;
        if let Some(bar) = bar {
            bar.inc(1)
        }
        Ok(())
    }

    /// Perform the first measured run, showing its elapsed time on the bar,
    /// and return how many runs this command needs in total.
    fn initial_run(&mut self, bar: Option<&ProgressBar>) -> Result<u64> {
        let iteration = BenchmarkIteration::Benchmark(0);
        let preparation_result = self.prepare(iteration)?;
        let preparation_overhead = preparation_result.map_or(Time::zero(), |res| {
            res.time_wall_clock + self.executor.time_overhead()
        });

        // Initial timing run
        if let Some(bar) = bar {
            start_initial_measurement(bar, Instant::now());
        }
        let measurement = self.executor.run_command_and_measure(
            self.command,
            iteration,
            None,
            self.output_policy,
        )?;
        self.validate_measurement(&measurement)?;
        self.all_succeeded = measurement.exit_status.success();

        let primary = self.options.metrics[0];
        if let Some(bar) = bar {
            let value = primary.metric.value(&measurement).unwrap();
            let estimate = primary.format(value);
            finish_initial_measurement(bar, format!("Current estimate: {}", estimate.green()));
        }

        let conclusion_result = self.conclude(iteration)?;
        let conclusion_overhead = conclusion_result.map_or(Time::zero(), |res| {
            res.time_wall_clock + self.executor.time_overhead()
        });

        // Determine number of benchmark runs. Keep this summation order: run
        // counts in snapshots depend on its rounding.
        let count = self.run_count(
            measurement.time_wall_clock
                + self.executor.time_overhead()
                + preparation_overhead
                + conclusion_overhead,
        );

        // Save the first result
        self.primary_total = primary.metric.value(&measurement).unwrap();
        self.measurements.push(measurement);
        Ok(count)
    }

    /// Return how many runs at `cost` each fill the minimum benchmarking time,
    /// within the bounds set by `--runs`, `--min-runs`, and `--max-runs`.
    fn run_count(&self, cost: Time) -> u64 {
        let runs_in_min_time =
            (self.options.min_benchmarking_time / cost).get::<quantity::ratio>() as u64;
        let min = cmp::max(runs_in_min_time, self.options.run_bounds.min);
        self.options
            .run_bounds
            .max
            .as_ref()
            .map(|max| cmp::min(min, *max))
            .unwrap_or(min)
    }

    /// Perform measured run `i` (from 1) between its preparation and
    /// conclusion, showing the current estimate on the bar.
    fn run_iteration(&mut self, i: u64, bar: Option<&ProgressBar>) -> Result<()> {
        let iteration = BenchmarkIteration::Benchmark(i);
        let primary = self.options.metrics[0];
        if let Some(bar) = bar {
            let mean = self.primary_total / self.measurements.len() as f64;
            bar.set_message(format!(
                "Current estimate: {}",
                primary.format(mean).green()
            ));
        }

        self.prepare(iteration)?;

        let measurement = self.executor.run_command_and_measure(
            self.command,
            iteration,
            None,
            self.output_policy,
        )?;
        self.validate_measurement(&measurement)?;
        let success = measurement.exit_status.success();
        self.primary_total += primary.metric.value(&measurement).unwrap();
        self.measurements.push(measurement);

        self.all_succeeded = self.all_succeeded && success;

        if let Some(bar) = bar {
            bar.inc(1)
        }

        self.conclude(iteration)?;
        Ok(())
    }

    /// Print the report and warnings for the completed runs, comparing them
    /// with the reference benchmark.
    fn print_summary(&self, reference: Option<&BenchmarkResult>) -> Result<()> {
        let measurements = &self.measurements;
        let primary = self.options.metrics[0];
        if self.options.output_style != OutputStyleOption::Disabled {
            report::print(
                self.number,
                &self.command.get_name_with_unused_parameters(),
                measurements,
                &self.options.metrics,
                self.options.skip_unavailable_metrics,
                reference,
            )?;
        }

        // Warnings
        let mut warnings = vec![];

        // Check execution time
        if self
            .options
            .metrics
            .iter()
            .any(|m| m.metric == Metric::TimeWallClock)
            && matches!(self.options.executor_kind, ExecutorKind::Shell(_))
            && measurements
                .wall_clock_times()
                .any(|t| t < MIN_EXECUTION_TIME)
        {
            warnings.push(Warnings::FastExecutionTime);
        }

        // Check program exit codes
        if !self.all_succeeded {
            warnings.push(Warnings::NonZeroExitCode);
        }

        // Check whether Linux could measure peak memory reliably
        if self
            .options
            .metrics
            .iter()
            .any(|selection| selection.metric == Metric::MemoryPeakResident)
        {
            let flagged = measurements
                .measurements
                .iter()
                .filter(|m| m.memory_unreliable)
                .count();
            if flagged > 0 {
                warnings.push(Warnings::UnreliablePeakMemory {
                    flagged,
                    runs: measurements.measurements.len(),
                });
            }
            // The host's accounting affects every benchmark, so mention it once.
            if self.number == 0 {
                #[cfg(target_os = "linux")]
                let coarse_batch = crate::util::linux::coarse_rss_batch();
                #[cfg(not(target_os = "linux"))]
                let coarse_batch: Option<(usize, usize)> = None;
                if let Some((cpus, pages)) = coarse_batch {
                    warnings.push(Warnings::ApproximateResidentMemory { cpus, pages });
                }
            }
        }

        // Run outlier detection
        let scores = measurements.modified_zscores(primary.metric);

        let outlier_warning_options = OutlierWarningOptions {
            warmup_in_use: self.options.warmup_count > 0,
            prepare_in_use: self
                .options
                .preparation_command
                .as_ref()
                .map(|v| v.len())
                .unwrap_or(0)
                > 0,
        };

        if scores[0] > OUTLIER_THRESHOLD {
            warnings.push(Warnings::InitialRunOutlier(
                primary,
                primary.metric.value(&measurements.measurements[0]).unwrap(),
                outlier_warning_options,
            ));
        } else if let Some(shift) = outlier_shift(&measurements.values(primary.metric)) {
            warnings.push(Warnings::Outliers(primary, shift, outlier_warning_options));
        }

        if !warnings.is_empty() {
            let mut stderr = io::stderr().lock();
            console_writeln!(stderr, " ")?;

            for warning in &warnings {
                console_writeln!(stderr, "  {}: {}", "Warning".yellow(), warning)?;
            }
        }

        if self.options.output_style != OutputStyleOption::Disabled {
            console_writeln!(io::stdout(), " ")?;
        }
        Ok(())
    }

    /// Return the result of the completed benchmark.
    fn into_result(self) -> BenchmarkResult {
        let command = self.command.get_command_line();
        let name = self.command.get_name();
        let name = (name != command).then_some(name);

        BenchmarkResult {
            command,
            name,
            environment: self
                .command
                .get_environment()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
            display_name: self.command.get_name_with_unused_parameters(),
            measurements: self.measurements,
            parameters: self
                .command
                .get_parameters()
                .iter()
                .map(|(name, value)| {
                    (
                        name.to_string(),
                        Parameter {
                            value: value.to_string(),
                        },
                    )
                })
                .collect(),
        }
    }

    /// Run the benchmark for a single command
    pub fn run(mut self, reference: Option<&BenchmarkResult>) -> Result<BenchmarkResult> {
        self.setup()?;

        // Warmup phase
        let style = self.options.output_style;
        if self.options.warmup_count > 0 {
            let bar = new_progress_bar(self.options.warmup_count, "Performing warmup runs", style);
            if let Some(bar) = &bar {
                set_benchmark_header(bar, self.progress_header.clone());
            }
            for i in 0..self.options.warmup_count {
                self.warmup(i, bar.as_ref())?;
            }
            if let Some(bar) = &bar {
                bar.finish_and_clear()
            }
        }

        // Set up progress bar (and spinner for initial measurement)
        let bar = new_progress_bar(self.options.run_bounds.min, self.initial_message(), style);
        if let Some(bar) = &bar {
            set_benchmark_header(bar, self.progress_header.clone());
        }
        let count = self.initial_run(bar.as_ref())?;
        if let Some(bar) = &bar {
            bar.set_length(count);
            bar.inc(1);
        }

        // Gather statistics (perform the actual benchmark)
        for i in 1..count {
            self.run_iteration(i, bar.as_ref())?;
        }
        if let Some(bar) = &bar {
            bar.finish_and_clear()
        }

        self.print_summary(reference)?;
        self.cleanup()?;
        Ok(self.into_result())
    }

    /// Return the progress message shown before the first measured run.
    fn initial_message(&self) -> &'static str {
        if self.preparation_command.is_some() {
            "Running preparation command"
        } else {
            "Initial run"
        }
    }
}

/// Tests for validating measurements.
#[cfg(test)]
mod tests {
    use super::executor::MockExecutor;
    use super::*;
    use crate::metric::{Metric, MetricSelection};

    /// Errors for missing metrics include the known cause.
    #[test]
    fn unavailable_metrics_name_their_cause() {
        let options = Options {
            metrics: MetricSelection::parse_list("time_wall_clock,instructions").unwrap(),
            ..Options::default()
        };
        let command = Command::new(None, "true");
        let executor = MockExecutor::new(None);
        let benchmark = Benchmark::new(0, &command, &options, &executor);

        // A missing counter with a known cause names it.
        let mut measurement = Measurement::default();
        measurement.hardware_counters.unavailable.push((
            Metric::Instructions,
            "it was counted during only 0% of the command's CPU time".to_owned(),
        ));
        assert_eq!(
            benchmark
                .validate_measurement(&measurement)
                .unwrap_err()
                .to_string(),
            "Metric 'instructions' is unavailable for 'true': it was counted during only 0% \
             of the command's CPU time."
        );

        // Without a known cause, the error points to the usual suspects.
        measurement.hardware_counters.unavailable.clear();
        assert!(benchmark
            .validate_measurement(&measurement)
            .unwrap_err()
            .to_string()
            .ends_with("Check platform support and hardware-counter permissions."));

        // A complete measurement passes.
        measurement.hardware_counters.instructions = Some(0);
        assert!(benchmark.validate_measurement(&measurement).is_ok());
    }
}
