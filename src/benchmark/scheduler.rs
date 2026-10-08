use super::benchmark_result::BenchmarkResult;
use super::executor::{Executor, MockExecutor, RawExecutor, ShellExecutor};
use super::Benchmark;

use crate::command::Commands;
use crate::export::ExportManager;
use crate::options::{ExecutorKind, Options};
use crate::output::progress_bar::{new_progress_bar, set_benchmark_header};

use anyhow::Result;
use rand::seq::SliceRandom;
use rand::Rng;

pub struct Scheduler<'a> {
    commands: &'a Commands<'a>,
    options: &'a Options,
    export_manager: &'a ExportManager,
    results: Vec<BenchmarkResult>,
}

impl<'a> Scheduler<'a> {
    pub fn new(
        commands: &'a Commands,
        options: &'a Options,
        export_manager: &'a ExportManager,
    ) -> Self {
        Self {
            commands,
            options,
            export_manager,
            results: vec![],
        }
    }

    pub fn run_benchmarks(&mut self) -> Result<()> {
        let mut executor: Box<dyn Executor> = match self.options.executor_kind {
            ExecutorKind::Raw => Box::new(RawExecutor::new(self.options)),
            ExecutorKind::Mock(ref shell) => Box::new(MockExecutor::new(shell.clone())),
            ExecutorKind::Shell(ref shell) => Box::new(ShellExecutor::new(shell, self.options)),
        };

        executor.calibrate()?;

        if self.options.interleave {
            return self.run_interleaved(&*executor, &mut rand::rng());
        }

        for (number, cmd) in self.commands.iter().enumerate() {
            self.results.push(
                Benchmark::new(number, cmd, self.options, &*executor).run(self.results.first())?,
            );

            // We export results after each individual benchmark, because
            // we would risk losing them if a later benchmark fails.
            self.export_manager.write_results(&self.results, true)?;
        }

        Ok(())
    }

    /// Run the commands in rounds, each a fresh random permutation of the
    /// commands, so that slow drift of the system affects all commands alike.
    /// Every command performs as many runs as the slowest one needs. Reports
    /// follow in input order once all rounds are done.
    fn run_interleaved(&mut self, executor: &dyn Executor, rng: &mut impl Rng) -> Result<()> {
        let options = self.options;
        let style = options.output_style;
        let mut benchmarks: Vec<Benchmark> = self
            .commands
            .iter()
            .enumerate()
            .map(|(number, command)| Benchmark::new(number, command, options, executor))
            .collect();
        let commands = benchmarks.len() as u64;
        let mut order: Vec<usize> = (0..benchmarks.len()).collect();

        // Perform the warmup rounds.
        if options.warmup_count > 0 {
            let bar = new_progress_bar(
                options.warmup_count.saturating_mul(commands),
                "Performing warmup runs",
                style,
            );
            for i in 0..options.warmup_count {
                order.shuffle(rng);
                for &index in &order {
                    let benchmark = &benchmarks[index];
                    if let Some(bar) = &bar {
                        set_benchmark_header(bar, benchmark.progress_header.clone());
                    }
                    benchmark.warmup(i, bar.as_ref())?;
                }
            }
            if let Some(bar) = &bar {
                bar.finish_and_clear()
            }
        }

        // Perform each command's initial run, which estimates how many runs it
        // needs. Clamping the estimates to the run bounds keeps their order,
        // so the smallest is the slowest command's count.
        let bar = new_progress_bar(
            options.run_bounds.min.saturating_mul(commands),
            "Initial run",
            style,
        );
        let mut rounds = u64::MAX;
        order.shuffle(rng);
        for &index in &order {
            let benchmark = &mut benchmarks[index];
            if let Some(bar) = &bar {
                set_benchmark_header(bar, benchmark.progress_header.clone());
                bar.set_message(benchmark.initial_message());
            }
            rounds = rounds.min(benchmark.initial_run(bar.as_ref())?);
            if let Some(bar) = &bar {
                bar.inc(1);
            }
        }
        if let Some(bar) = &bar {
            bar.set_length(rounds.saturating_mul(commands));
        }

        // Perform the remaining rounds, showing the running command's estimate.
        for round in 1..rounds {
            order.shuffle(rng);
            for &index in &order {
                let benchmark = &mut benchmarks[index];
                // $HYPERFINE_ITERATION counts each command's runs.
                debug_assert_eq!(benchmark.measurements.len() as u64, round);
                if let Some(bar) = &bar {
                    set_benchmark_header(bar, benchmark.progress_header.clone());
                }
                benchmark.run_iteration(round, bar.as_ref())?;
            }
        }
        if let Some(bar) = &bar {
            bar.finish_and_clear()
        }

        // Report in input order, comparing with the first command.
        for benchmark in benchmarks {
            benchmark.print_summary(self.results.first())?;
            self.results.push(benchmark.into_result());
        }

        // Only intermediate calls write file exports.
        self.export_manager.write_results(&self.results, true)
    }

    pub fn final_export(&self) -> Result<()> {
        self.export_manager.write_results(&self.results, false)
    }
}

#[cfg(test)]
fn generate_results(args: &[&'static str]) -> Result<Vec<BenchmarkResult>> {
    use crate::cli::get_cli_arguments;

    let args = ["hyperfine", "--debug-mode", "--style=none"]
        .iter()
        .chain(args);
    let cli_arguments = get_cli_arguments(args);
    let mut options = Options::from_cli_arguments(&cli_arguments)?;

    assert_eq!(options.executor_kind, ExecutorKind::Mock(None));

    let commands = Commands::from_cli_arguments(&cli_arguments)?;
    let export_manager = ExportManager::from_cli_arguments(&cli_arguments, &options.metrics)?;

    options.validate_against_command_list(&commands)?;

    let mut scheduler = Scheduler::new(&commands, &options, &export_manager);

    scheduler.run_benchmarks()?;
    Ok(scheduler.results)
}

#[test]
fn scheduler_basic() -> Result<()> {
    insta::assert_yaml_snapshot!(generate_results(&["--runs=2", "sleep 0.123", "sleep 0.456"])?, @"
    - command: sleep 0.123
      measurements:
        - time_wall_clock:
            value: 0.123
            unit: second
          time_cpu:
            value: 0
            unit: second
          time_user:
            value: 0
            unit: second
          time_system:
            value: 0
            unit: second
          memory_peak_resident:
            value: 0
            unit: byte
          exit_code: 0
        - time_wall_clock:
            value: 0.123
            unit: second
          time_cpu:
            value: 0
            unit: second
          time_user:
            value: 0
            unit: second
          time_system:
            value: 0
            unit: second
          memory_peak_resident:
            value: 0
            unit: byte
          exit_code: 0
    - command: sleep 0.456
      measurements:
        - time_wall_clock:
            value: 0.456
            unit: second
          time_cpu:
            value: 0
            unit: second
          time_user:
            value: 0
            unit: second
          time_system:
            value: 0
            unit: second
          memory_peak_resident:
            value: 0
            unit: byte
          exit_code: 0
        - time_wall_clock:
            value: 0.456
            unit: second
          time_cpu:
            value: 0
            unit: second
          time_user:
            value: 0
            unit: second
          time_system:
            value: 0
            unit: second
          memory_peak_resident:
            value: 0
            unit: byte
          exit_code: 0
    ");

    Ok(())
}

/// Interleaving changes only the order of runs, not the results.
#[test]
fn interleaved_results_equal_sequential_ones() -> Result<()> {
    let commands = ["--runs=2", "sleep 0.123", "sleep 0.456"];
    let interleaved = generate_results(&[&["--interleave"][..], &commands[..]].concat())?;
    assert_eq!(interleaved, generate_results(&commands)?);
    Ok(())
}

/// Every round, warmup rounds included, runs the commands in the order of a
/// fresh shuffle with the injected random number generator.
#[test]
fn interleaved_rounds_are_shuffled_independently() -> Result<()> {
    use crate::cli::get_cli_arguments;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    const SEED: u64 = 21;
    let names = ["sleep 0.1", "sleep 0.2", "sleep 0.3", "sleep 0.4"];

    // Run four commands with two warmup rounds and three measured rounds.
    let mut args = vec![
        "hyperfine",
        "--debug-mode",
        "--style=none",
        "--interleave",
        "--warmup=2",
        "--runs=3",
    ];
    args.extend(names);
    let cli_arguments = get_cli_arguments(args);
    let mut options = Options::from_cli_arguments(&cli_arguments)?;
    let commands = Commands::from_cli_arguments(&cli_arguments)?;
    options.validate_against_command_list(&commands)?;
    let export_manager = ExportManager::from_cli_arguments(&cli_arguments, &options.metrics)?;
    let executor = MockExecutor::new(None);
    let mut scheduler = Scheduler::new(&commands, &options, &export_manager);
    scheduler.run_interleaved(&executor, &mut StdRng::seed_from_u64(SEED))?;

    // Each round must follow the next permutation from the same seed.
    let mut rng = StdRng::seed_from_u64(SEED);
    let mut order: Vec<usize> = (0..names.len()).collect();
    let rounds: Vec<Vec<&str>> = (0..5)
        .map(|_| {
            order.shuffle(&mut rng);
            order.iter().map(|&index| names[index]).collect()
        })
        .collect();
    assert_eq!(executor.runs(), rounds.concat());

    // The seed must produce different orders, or this test proves nothing.
    assert!(rounds.windows(2).any(|pair| pair[0] != pair[1]));
    assert_eq!(scheduler.results.len(), names.len());
    Ok(())
}
