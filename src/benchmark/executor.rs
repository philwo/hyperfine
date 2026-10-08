#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::ExitStatus;

use crate::benchmark::measurement::Measurement;
use crate::benchmark::measurement::Measurements;
use crate::command::Command;
use crate::metric::{Metric, MetricSelection};
use crate::options::{CmdFailureAction, CommandOutputPolicy, Options, OutputStyleOption, Shell};
use crate::output::progress_bar::get_progress_bar;
use crate::quantity::{second, Information, Time, Zero};
use crate::shell_syntax;
use crate::timer::{execute_and_measure, Collection};
use crate::util::randomized_environment_offset;

use anyhow::{anyhow, bail, Result};

#[derive(Clone, Copy)]
pub enum BenchmarkIteration {
    NonBenchmarkRun,
    Warmup(u64),
    Benchmark(u64),
}

impl BenchmarkIteration {
    pub fn to_env_var_value(&self) -> Option<String> {
        match self {
            BenchmarkIteration::NonBenchmarkRun => None,
            BenchmarkIteration::Warmup(i) => Some(format!("warmup-{}", i)),
            BenchmarkIteration::Benchmark(i) => Some(format!("{}", i)),
        }
    }
}

/// Whose run is measured: the benchmarked command, or a setup, prepare,
/// conclude, or cleanup command.
#[derive(Clone, Copy, Debug)]
enum Role {
    Benchmarked,
    Lifecycle,
}

/// Decide what a run collects besides its times. Only measured runs of the
/// benchmarked command collect anything, and only what the selected metrics
/// need: counting perturbs the command, so warmups and other runs stay
/// uninstrumented.
fn collection(
    role: Role,
    iteration: BenchmarkIteration,
    metrics: &[MetricSelection],
) -> Collection {
    match (role, iteration) {
        (Role::Benchmarked, BenchmarkIteration::Benchmark(_)) => Collection {
            counters: metrics
                .iter()
                .map(|selection| selection.metric)
                .filter(|metric| metric.is_counter())
                .collect(),
            check_memory: metrics
                .iter()
                .any(|selection| selection.metric == Metric::MemoryPeakResident),
        },
        _ => Collection::default(),
    }
}

/// Hints that replace the generic advice when a command fails.
#[derive(Debug, Default, PartialEq)]
struct FailureHints {
    /// The hint for a command that could not be started.
    spawn: Option<String>,
    /// The hint for a command that exited with a failure.
    exit: Option<String>,
}

impl FailureHints {
    /// Return hints for a command run without a shell: shell syntax in it was
    /// passed on literally, which likely caused the failure, and on Windows,
    /// cmd.exe builtins can't be started as programs.
    fn without_shell(command: &Command<'_>) -> Self {
        let command_line = command.get_command_line();
        let syntax = shell_syntax::find(&command_line, |name| command.defines_variable(name))
            .into_iter()
            .next()
            .map(|syntax| {
                format!(
                "It contains shell syntax ('{}') that was passed on literally without a shell. \
                 Use '-S'/'--shell=default' to interpret it.",
                syntax.word()
            )
            });
        let builtin = (cfg!(windows) && shell_syntax::runs_cmd_builtin(&command_line)).then(|| {
            "It runs a cmd.exe builtin, which isn't a program. Use '-S'/'--shell=default' \
             to run it in cmd.exe."
                .to_owned()
        });
        Self {
            spawn: builtin.or_else(|| syntax.clone()),
            exit: syntax,
        }
    }
}

pub trait Executor {
    /// Run the given command and measure the execution time
    fn run_command_and_measure(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        command_failure_action: Option<CmdFailureAction>,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement>;

    /// Run a lifecycle command through a shell, always treating failures as errors.
    fn run_intermediate_command_and_measure(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        self.run_command_and_measure(
            command,
            iteration,
            Some(CmdFailureAction::RaiseError),
            output_policy,
        )
    }

    /// Perform a calibration of this executor. For example,
    /// when running commands through a shell, we need to
    /// measure the shell spawning time separately in order
    /// to subtract it from the full runtime later.
    fn calibrate(&mut self) -> Result<()>;

    /// Return the time overhead for this executor when
    /// performing a measurement. This should return the time
    /// that is being used in addition to the actual runtime
    /// of the command.
    fn time_overhead(&self) -> Time;
}

#[allow(clippy::too_many_arguments)]
fn run_command_and_measure_common(
    mut command: std::process::Command,
    iteration: BenchmarkIteration,
    command_failure_action: Option<CmdFailureAction>,
    options: &Options,
    command_output_policy: &CommandOutputPolicy,
    command_name: &str,
    collection: &Collection,
    hints: &FailureHints,
) -> Result<Measurement> {
    let stdin = options.command_input_policy.get_stdin()?;
    let (stdout, stderr) = command_output_policy.get_stdout_stderr()?;
    command.stdin(stdin).stdout(stdout).stderr(stderr);

    command.env(
        "HYPERFINE_RANDOMIZED_ENVIRONMENT_OFFSET",
        randomized_environment_offset::value(),
    );

    if let Some(value) = iteration.to_env_var_value() {
        command.env("HYPERFINE_ITERATION", value);
    }

    let measurement = execute_and_measure(command, collection).map_err(|error| {
        let error = error.context(format!("Failed to run command '{command_name}'"));
        match &hints.spawn {
            Some(hint) => anyhow!("{error:#}. {hint}"),
            None => error,
        }
    })?;

    if !measurement.exit_status.success() {
        use crate::util::exit_code::extract_exit_code;

        let show_ignore_failure_hint = command_failure_action.is_none();
        let should_fail = match command_failure_action
            .as_ref()
            .unwrap_or(&options.command_failure_action)
        {
            CmdFailureAction::RaiseError => true,
            CmdFailureAction::IgnoreAllFailures => false,
            CmdFailureAction::IgnoreSpecificFailures(codes) => {
                // Only fail if the exit code is not in the list of codes to ignore
                if let Some(exit_code) = extract_exit_code(measurement.exit_status) {
                    !codes.contains(&exit_code)
                } else {
                    // If we can't extract an exit code, treat it as a failure
                    true
                }
            }
        };

        if should_fail {
            let when = match iteration {
                BenchmarkIteration::NonBenchmarkRun => "a non-benchmark run".to_string(),
                BenchmarkIteration::Warmup(0) => "the first warmup run".to_string(),
                BenchmarkIteration::Warmup(i) => format!("warmup iteration {i}"),
                BenchmarkIteration::Benchmark(0) => "the first benchmark run".to_string(),
                BenchmarkIteration::Benchmark(i) => format!("benchmark iteration {i}"),
            };
            let cause = measurement.exit_status.code().map_or_else(
                || "was terminated by a signal".to_owned(),
                |code| format!("terminated with non-zero exit code {code}"),
            );
            let hint = match &hints.exit {
                Some(hint) => format!(
                    " {hint} Alternatively, use the '--show-output' option to debug what went wrong."
                ),
                None if show_ignore_failure_hint => {
                    " Use the '-i'/'--ignore-failure' option if you want to ignore this. \
                     Alternatively, use the '--show-output' option to debug what went wrong."
                        .to_owned()
                }
                None => " Use the '--show-output' option to debug what went wrong.".to_owned(),
            };
            bail!("Command '{command_name}' {cause} in {when}.{hint}");
        }
    }

    Ok(measurement)
}

pub struct RawExecutor<'a> {
    options: &'a Options,
}

impl<'a> RawExecutor<'a> {
    pub fn new(options: &'a Options) -> Self {
        RawExecutor { options }
    }
}

impl Executor for RawExecutor<'_> {
    fn run_command_and_measure(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        command_failure_action: Option<CmdFailureAction>,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        run_command_and_measure_common(
            command.get_command()?,
            iteration,
            command_failure_action,
            self.options,
            output_policy,
            &command.get_command_line(),
            &collection(Role::Benchmarked, iteration, &self.options.metrics),
            &FailureHints::without_shell(command),
        )
    }

    fn run_intermediate_command_and_measure(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        // Keep shell startup in the hook's duration: raw benchmarks have no
        // calibrated shell overhead to add back when estimating the run count.
        ShellExecutor::new(&Shell::platform_default(), self.options)
            .run_intermediate_command_and_measure(command, iteration, output_policy)
    }

    fn calibrate(&mut self) -> Result<()> {
        Ok(())
    }

    fn time_overhead(&self) -> Time {
        Time::zero()
    }
}

pub struct ShellExecutor<'a> {
    options: &'a Options,
    shell: &'a Shell,
    shell_spawning_time: Option<Measurement>,
}

impl<'a> ShellExecutor<'a> {
    pub fn new(shell: &'a Shell, options: &'a Options) -> Self {
        ShellExecutor {
            shell,
            options,
            shell_spawning_time: None,
        }
    }

    /// Run a command in the shell and measure it, minus the calibrated shell
    /// spawning time.
    fn run(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        command_failure_action: Option<CmdFailureAction>,
        output_policy: &CommandOutputPolicy,
        role: Role,
    ) -> Result<Measurement> {
        let on_windows_cmd = cfg!(windows) && *self.shell == Shell::Default("cmd.exe");
        let mut command_builder = self.shell.command();
        command_builder.envs(command.get_environment());
        command_builder.arg(if on_windows_cmd { "/C" } else { "-c" });

        // Windows needs special treatment for its behavior on parsing cmd arguments
        if on_windows_cmd {
            #[cfg(windows)]
            command_builder.raw_arg(command.get_command_line());
        } else {
            command_builder.arg(command.get_command_line());
        }

        let mut measurement = run_command_and_measure_common(
            command_builder,
            iteration,
            command_failure_action,
            self.options,
            output_policy,
            &command.get_command_line(),
            &collection(role, iteration, &self.options.metrics),
            &FailureHints::default(),
        )?;

        // Subtract shell spawning time
        fn ensure_non_negative(time: Time) -> Time {
            if time < Time::zero() {
                Time::zero()
            } else {
                time
            }
        }

        if let Some(ref spawning_time) = self.shell_spawning_time {
            measurement.time_wall_clock =
                ensure_non_negative(measurement.time_wall_clock - spawning_time.time_wall_clock);
            measurement.time_user =
                ensure_non_negative(measurement.time_user - spawning_time.time_user);
            measurement.time_system =
                ensure_non_negative(measurement.time_system - spawning_time.time_system);
            measurement.time_cpu = measurement.time_user + measurement.time_system;
        }

        Ok(measurement)
    }
}

impl Executor for ShellExecutor<'_> {
    fn run_command_and_measure(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        command_failure_action: Option<CmdFailureAction>,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        self.run(
            command,
            iteration,
            command_failure_action,
            output_policy,
            Role::Benchmarked,
        )
    }

    fn run_intermediate_command_and_measure(
        &self,
        command: &Command<'_>,
        iteration: BenchmarkIteration,
        output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        self.run(
            command,
            iteration,
            Some(CmdFailureAction::RaiseError),
            output_policy,
            Role::Lifecycle,
        )
    }

    /// Measure the average shell spawning time
    fn calibrate(&mut self) -> Result<()> {
        const COUNT: u64 = 50;
        let progress_bar = if self.options.output_style != OutputStyleOption::Disabled {
            Some(get_progress_bar(
                COUNT,
                "Measuring shell spawning time",
                self.options.output_style,
            ))
        } else {
            None
        };

        let mut measurements = Measurements::default();

        for _ in 0..COUNT {
            // Just run the shell without any command
            let measurement = self.run_command_and_measure(
                &Command::new(None, ""),
                BenchmarkIteration::NonBenchmarkRun,
                None,
                &CommandOutputPolicy::Null,
            );

            match measurement {
                Err(_) => {
                    let shell_cmd = if cfg!(windows) {
                        format!("{} /C \"\"", self.shell)
                    } else {
                        format!("{} -c \"\"", self.shell)
                    };

                    bail!(
                        "Could not measure shell execution time. Make sure you can run '{}'.",
                        shell_cmd
                    );
                }
                Ok(result) => {
                    measurements.push(result);
                }
            }

            if let Some(bar) = progress_bar.as_ref() {
                bar.inc(1)
            }
        }

        if let Some(bar) = progress_bar.as_ref() {
            bar.finish_and_clear()
        }

        self.shell_spawning_time = Some(Measurement {
            time_wall_clock: measurements.time_wall_clock_mean(),
            time_cpu: measurements.time_user_mean() + measurements.time_system_mean(),
            time_user: measurements.time_user_mean(),
            time_system: measurements.time_system_mean(),
            memory_peak_resident: None,
            memory_unreliable: false,
            hardware_counters: Default::default(),
            exit_status: ExitStatus::default(),
        });

        Ok(())
    }

    fn time_overhead(&self) -> Time {
        self.shell_spawning_time.as_ref().unwrap().time_wall_clock
    }
}

#[derive(Clone)]
pub struct MockExecutor {
    shell: Option<String>,
    /// The command lines run so far, in order.
    #[cfg(test)]
    runs: std::cell::RefCell<Vec<String>>,
}

impl MockExecutor {
    pub fn new(shell: Option<String>) -> Self {
        MockExecutor {
            shell,
            #[cfg(test)]
            runs: Default::default(),
        }
    }

    /// Return the command lines run so far, in order.
    #[cfg(test)]
    pub fn runs(&self) -> Vec<String> {
        self.runs.borrow().clone()
    }

    fn extract_time<S: AsRef<str>>(sleep_command: S) -> Time {
        assert!(sleep_command.as_ref().starts_with("sleep "));
        Time::new::<second>(
            sleep_command
                .as_ref()
                .trim_start_matches("sleep ")
                .parse::<f64>()
                .unwrap(),
        )
    }
}

impl Executor for MockExecutor {
    fn run_command_and_measure(
        &self,
        command: &Command<'_>,
        _iteration: BenchmarkIteration,
        _command_failure_action: Option<CmdFailureAction>,
        _output_policy: &CommandOutputPolicy,
    ) -> Result<Measurement> {
        #[cfg(test)]
        self.runs.borrow_mut().push(command.get_command_line());

        #[cfg(unix)]
        let exit_status = {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(0)
        };

        #[cfg(windows)]
        let exit_status = {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(0)
        };

        Ok(Measurement {
            time_wall_clock: Self::extract_time(command.get_command_line()),
            time_cpu: Time::zero(),
            time_user: Time::zero(),
            time_system: Time::zero(),
            memory_peak_resident: Some(Information::zero()),
            memory_unreliable: false,
            hardware_counters: Default::default(),
            exit_status,
        })
    }

    fn calibrate(&mut self) -> Result<()> {
        Ok(())
    }

    fn time_overhead(&self) -> Time {
        match &self.shell {
            None => Time::zero(),
            Some(shell) => Self::extract_time(shell),
        }
    }
}

#[test]
fn test_mock_executor_extract_time() {
    assert_eq!(
        MockExecutor::extract_time("sleep 0.1"),
        Time::new::<second>(0.1)
    );
}

/// Only measured runs of the benchmarked command count, and only the selected
/// counters; they check peak memory only if it is selected.
#[test]
fn only_measured_runs_of_the_benchmarked_command_collect_counters() {
    use BenchmarkIteration::{Benchmark, NonBenchmarkRun, Warmup};

    let metrics = MetricSelection::parse_list(
        "time_wall_clock,instructions,memory_peak_resident,branch_misses",
    )
    .unwrap();

    // Warmups, calibration, and lifecycle commands are never instrumented.
    for (role, iteration) in [
        (Role::Benchmarked, Warmup(0)),
        (Role::Benchmarked, NonBenchmarkRun),
        (Role::Lifecycle, NonBenchmarkRun),
        (Role::Lifecycle, Warmup(1)),
        (Role::Lifecycle, Benchmark(0)),
        (Role::Lifecycle, Benchmark(5)),
    ] {
        assert_eq!(
            collection(role, iteration, &metrics),
            Collection::default(),
            "{role:?}"
        );
    }

    // Measured runs count exactly the selected counter metrics.
    for i in [0, 7] {
        assert_eq!(
            collection(Role::Benchmarked, Benchmark(i), &metrics),
            Collection {
                counters: vec![Metric::Instructions, Metric::BranchMisses],
                check_memory: true,
            }
        );
    }
    let without_counters =
        MetricSelection::parse_list("time_wall_clock,memory_peak_resident").unwrap();
    assert_eq!(
        collection(Role::Benchmarked, Benchmark(0), &without_counters),
        Collection {
            counters: vec![],
            check_memory: true,
        }
    );

    // Without memory, hyperfine's own peak memory isn't read either.
    let time = MetricSelection::parse_list("time_wall_clock,time_cpu").unwrap();
    assert_eq!(
        collection(Role::Benchmarked, Benchmark(0), &time),
        Collection::default()
    );
}
