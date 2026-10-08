use std::{fs::File, io::Read, path::PathBuf};

use tempfile::{tempdir, TempDir};

mod common;
use common::hyperfine;

struct ExecutionOrderTest {
    cmd: assert_cmd::Command,
    expected_content: String,
    logfile_path: PathBuf,
    #[allow(dead_code)]
    tempdir: TempDir,
}

impl ExecutionOrderTest {
    fn new() -> Self {
        let tempdir = tempdir().unwrap();
        let logfile_path = tempdir.path().join("output.log");
        let mut cmd = hyperfine();
        cmd.arg("-S");

        ExecutionOrderTest {
            cmd,
            expected_content: String::new(),
            logfile_path,
            tempdir,
        }
    }

    fn arg<S: AsRef<str>>(&mut self, arg: S) -> &mut Self {
        self.cmd.arg(arg.as_ref());
        self
    }

    fn get_command(&self, output: &str) -> String {
        format!(
            "echo {output} >> {path}",
            output = output,
            path = self.logfile_path.to_string_lossy()
        )
    }

    fn command(&mut self, output: &str) -> &mut Self {
        self.arg(self.get_command(output));
        self
    }

    fn setup(&mut self, output: &str) -> &mut Self {
        self.arg("--setup");
        self.command(output)
    }

    fn prepare(&mut self, output: &str) -> &mut Self {
        self.arg("--prepare");
        self.command(output)
    }

    fn conclude(&mut self, output: &str) -> &mut Self {
        self.arg("--conclude");
        self.command(output)
    }

    fn cleanup(&mut self, output: &str) -> &mut Self {
        self.arg("--cleanup");
        self.command(output)
    }

    fn expect_output(&mut self, output: &str) -> &mut Self {
        self.expected_content.push_str(output);

        #[cfg(windows)]
        {
            self.expected_content.push_str(" \r");
        }

        self.expected_content.push('\n');
        self
    }

    fn run(&mut self) {
        self.cmd.assert().success();

        let mut f = File::open(&self.logfile_path).unwrap();
        let mut content = String::new();
        f.read_to_string(&mut content).unwrap();

        assert_eq!(content, self.expected_content);
    }
}

impl Default for ExecutionOrderTest {
    fn default() -> Self {
        Self::new()
    }
}

#[test]
fn benchmarks_are_executed_sequentially_one() {
    ExecutionOrderTest::new()
        .arg("--runs=1")
        .command("command 1")
        .command("command 2")
        .expect_output("command 1")
        .expect_output("command 2")
        .run();
}

#[test]
fn benchmarks_are_executed_sequentially() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .command("command 1")
        .command("command 2")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("command 2")
        .expect_output("command 2")
        .run();
}

#[test]
fn warmup_runs_are_executed_before_benchmarking_runs() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .arg("--warmup=3")
        .command("command 1")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("command 1")
        .run();
}

#[test]
fn setup_commands_are_executed_before_each_series_of_timing_runs() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .setup("setup")
        .command("command 1")
        .command("command 2")
        .expect_output("setup")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("setup")
        .expect_output("command 2")
        .expect_output("command 2")
        .run();
}

#[test]
fn prepare_commands_are_executed_before_each_timing_run() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .prepare("prepare")
        .command("command 1")
        .command("command 2")
        .expect_output("prepare")
        .expect_output("command 1")
        .expect_output("prepare")
        .expect_output("command 1")
        .expect_output("prepare")
        .expect_output("command 2")
        .expect_output("prepare")
        .expect_output("command 2")
        .run();
}

#[test]
fn conclude_commands_are_executed_after_each_timing_run() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .conclude("conclude")
        .command("command 1")
        .command("command 2")
        .expect_output("command 1")
        .expect_output("conclude")
        .expect_output("command 1")
        .expect_output("conclude")
        .expect_output("command 2")
        .expect_output("conclude")
        .expect_output("command 2")
        .expect_output("conclude")
        .run();
}

#[test]
fn prepare_commands_are_executed_before_each_warmup() {
    ExecutionOrderTest::new()
        .arg("--warmup=2")
        .arg("--runs=1")
        .prepare("prepare")
        .command("command 1")
        .command("command 2")
        // warmup 1
        .expect_output("prepare")
        .expect_output("command 1")
        .expect_output("prepare")
        .expect_output("command 1")
        // benchmark 1
        .expect_output("prepare")
        .expect_output("command 1")
        // warmup 2
        .expect_output("prepare")
        .expect_output("command 2")
        .expect_output("prepare")
        .expect_output("command 2")
        // benchmark 2
        .expect_output("prepare")
        .expect_output("command 2")
        .run();
}

#[test]
fn conclude_commands_are_executed_after_each_warmup() {
    ExecutionOrderTest::new()
        .arg("--warmup=2")
        .arg("--runs=1")
        .conclude("conclude")
        .command("command 1")
        .command("command 2")
        // warmup 1
        .expect_output("command 1")
        .expect_output("conclude")
        .expect_output("command 1")
        .expect_output("conclude")
        // benchmark 1
        .expect_output("command 1")
        .expect_output("conclude")
        // warmup 2
        .expect_output("command 2")
        .expect_output("conclude")
        .expect_output("command 2")
        .expect_output("conclude")
        // benchmark 2
        .expect_output("command 2")
        .expect_output("conclude")
        .run();
}

#[test]
fn cleanup_commands_are_executed_once_after_each_benchmark() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .cleanup("cleanup")
        .command("command 1")
        .command("command 2")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("cleanup")
        .expect_output("command 2")
        .expect_output("command 2")
        .expect_output("cleanup")
        .run();
}

#[test]
fn setup_prepare_cleanup_combined() {
    ExecutionOrderTest::new()
        .arg("--warmup=1")
        .arg("--runs=2")
        .setup("setup")
        .prepare("prepare")
        .command("command1")
        .command("command2")
        .cleanup("cleanup")
        // 1
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("cleanup")
        // 2
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("cleanup")
        .run();
}

#[test]
fn setup_prepare_conclude_cleanup_combined() {
    ExecutionOrderTest::new()
        .arg("--warmup=1")
        .arg("--runs=2")
        .setup("setup")
        .prepare("prepare")
        .command("command1")
        .command("command2")
        .conclude("conclude")
        .cleanup("cleanup")
        // 1
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("conclude")
        .expect_output("cleanup")
        // 2
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("conclude")
        .expect_output("cleanup")
        .run();
}

#[test]
fn single_parameter_value() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .arg("--parameter-list")
        .arg("number")
        .arg("1,2,3")
        .command("command {number}")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("command 2")
        .expect_output("command 2")
        .expect_output("command 3")
        .expect_output("command 3")
        .run();
}

#[test]
fn multiple_parameter_values() {
    ExecutionOrderTest::new()
        .arg("--runs=2")
        .arg("--parameter-list")
        .arg("number")
        .arg("1,2,3")
        .arg("--parameter-list")
        .arg("letter")
        .arg("a,b")
        .command("command {number} {letter}")
        .expect_output("command 1 a")
        .expect_output("command 1 a")
        .expect_output("command 2 a")
        .expect_output("command 2 a")
        .expect_output("command 3 a")
        .expect_output("command 3 a")
        .expect_output("command 1 b")
        .expect_output("command 1 b")
        .expect_output("command 2 b")
        .expect_output("command 2 b")
        .expect_output("command 3 b")
        .expect_output("command 3 b")
        .run();
}

#[test]
fn commands_execute_in_input_order() {
    ExecutionOrderTest::new()
        .arg("--runs=1")
        .command("reference")
        .command("command 1")
        .command("command 2")
        .expect_output("reference")
        .expect_output("command 1")
        .expect_output("command 2")
        .run();
}

#[test]
fn repeated_commands_execute_separately() {
    ExecutionOrderTest::new()
        .arg("--runs=1")
        .command("command 1")
        .command("command 1")
        .command("command 2")
        .expect_output("command 1")
        .expect_output("command 1")
        .expect_output("command 2")
        .run();
}

#[test]
fn setup_prepare_reference_conclude_cleanup_combined() {
    ExecutionOrderTest::new()
        .arg("--warmup=1")
        .arg("--runs=2")
        .setup("setup")
        .prepare("prepare")
        .command("reference")
        .command("command1")
        .command("command2")
        .conclude("conclude")
        .cleanup("cleanup")
        // reference
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("reference")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("reference")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("reference")
        .expect_output("conclude")
        .expect_output("cleanup")
        // 1
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command1")
        .expect_output("conclude")
        .expect_output("cleanup")
        // 2
        .expect_output("setup")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("conclude")
        .expect_output("prepare")
        .expect_output("command2")
        .expect_output("conclude")
        .expect_output("cleanup")
        .run();
}

#[test]
fn setup_separate_prepare_separate_conclude_cleanup_combined() {
    ExecutionOrderTest::new()
        .arg("--warmup=1")
        .arg("--runs=2")
        .setup("setup")
        .cleanup("cleanup")
        .prepare("prepare1")
        .command("command1")
        .conclude("conclude1")
        .prepare("prepare2")
        .command("command2")
        .conclude("conclude2")
        // 1
        .expect_output("setup")
        .expect_output("prepare1")
        .expect_output("command1")
        .expect_output("conclude1")
        .expect_output("prepare1")
        .expect_output("command1")
        .expect_output("conclude1")
        .expect_output("prepare1")
        .expect_output("command1")
        .expect_output("conclude1")
        .expect_output("cleanup")
        // 2
        .expect_output("setup")
        .expect_output("prepare2")
        .expect_output("command2")
        .expect_output("conclude2")
        .expect_output("prepare2")
        .expect_output("command2")
        .expect_output("conclude2")
        .expect_output("prepare2")
        .expect_output("command2")
        .expect_output("conclude2")
        .expect_output("cleanup")
        .run();
}

#[test]
fn setup_separate_prepare_reference_separate_conclude_cleanup_combined() {
    ExecutionOrderTest::new()
        .arg("--warmup=1")
        .arg("--runs=2")
        .setup("setup")
        .cleanup("cleanup")
        .prepare("prepareref")
        .command("reference")
        .conclude("concluderef")
        .prepare("prepare1")
        .command("command1")
        .conclude("conclude1")
        .prepare("prepare2")
        .command("command2")
        .conclude("conclude2")
        // reference
        .expect_output("setup")
        .expect_output("prepareref")
        .expect_output("reference")
        .expect_output("concluderef")
        .expect_output("prepareref")
        .expect_output("reference")
        .expect_output("concluderef")
        .expect_output("prepareref")
        .expect_output("reference")
        .expect_output("concluderef")
        .expect_output("cleanup")
        // 1
        .expect_output("setup")
        .expect_output("prepare1")
        .expect_output("command1")
        .expect_output("conclude1")
        .expect_output("prepare1")
        .expect_output("command1")
        .expect_output("conclude1")
        .expect_output("prepare1")
        .expect_output("command1")
        .expect_output("conclude1")
        .expect_output("cleanup")
        // 2
        .expect_output("setup")
        .expect_output("prepare2")
        .expect_output("command2")
        .expect_output("conclude2")
        .expect_output("prepare2")
        .expect_output("command2")
        .expect_output("conclude2")
        .expect_output("prepare2")
        .expect_output("command2")
        .expect_output("conclude2")
        .expect_output("cleanup")
        .run();
}

/// Run hyperfine with `--interleave` and the given arguments, in which
/// `log:TEXT` stands for a shell command that appends TEXT and the current
/// `$HYPERFINE_ITERATION` to a log, and return the logged lines.
fn interleaved_log(interleave: bool, args: &[&str]) -> Vec<String> {
    let tempdir = tempdir().unwrap();
    let path = tempdir.path().join("output.log");
    let iteration = if cfg!(windows) {
        "%HYPERFINE_ITERATION%"
    } else {
        "$HYPERFINE_ITERATION"
    };

    // Run the benchmark, writing each logged line with its iteration.
    let mut cmd = hyperfine();
    cmd.arg("-S");
    if interleave {
        cmd.arg("--interleave");
    }
    for arg in args {
        match arg.strip_prefix("log:") {
            Some(text) => cmd.arg(format!(
                "echo {text} {iteration} >> \"{}\"",
                path.to_string_lossy()
            )),
            None => cmd.arg(arg),
        };
    }
    cmd.assert().success();

    // cmd.exe's echo keeps the space before the redirection.
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| line.trim_end().to_owned())
        .collect()
}

/// Split a log into rounds of `size` lines and sort each round.
fn sorted_rounds(log: &[String], size: usize) -> Vec<Vec<String>> {
    log.chunks(size)
        .map(|round| {
            let mut round = round.to_vec();
            round.sort();
            round
        })
        .collect()
}

/// Every round is a permutation of the commands, warmup rounds first, and
/// each command counts its own iterations.
#[test]
fn interleaved_rounds_are_permutations_of_the_commands() {
    let log = interleaved_log(true, &["--runs=3", "--warmup=2", "log:A", "log:B", "log:C"]);
    let expected: Vec<Vec<String>> = ["warmup-0", "warmup-1", "0", "1", "2"]
        .iter()
        .map(|iteration| {
            ["A", "B", "C"]
                .iter()
                .map(|name| format!("{name} {iteration}"))
                .collect()
        })
        .collect();
    assert_eq!(sorted_rounds(&log, 3), expected);
}

/// Prepare and conclude commands run right before and after their command's
/// run, whether they are shared or given per command.
#[test]
fn interleaved_prepare_and_conclude_stay_with_their_run() {
    for per_command in [false, true] {
        let mut args = vec!["--runs=2", "--warmup=1"];
        if per_command {
            args.extend(["--prepare", "log:prepare-A", "--prepare", "log:prepare-B"]);
            args.extend([
                "--conclude",
                "log:conclude-A",
                "--conclude",
                "log:conclude-B",
            ]);
        } else {
            args.extend(["--prepare", "log:prepare", "--conclude", "log:conclude"]);
        }
        args.extend(["log:A", "log:B"]);
        let log = interleaved_log(true, &args);

        // Every run is a prepare, run, conclude triple of one command.
        assert_eq!(log.len(), 3 * 3 * 2, "{:?}", log);
        for triple in log.chunks(3) {
            let (name, iteration) = triple[1].split_once(' ').unwrap();
            let suffix = if per_command {
                format!("-{name}")
            } else {
                String::new()
            };
            assert_eq!(
                triple,
                [
                    format!("prepare{suffix} {iteration}"),
                    format!("{name} {iteration}"),
                    format!("conclude{suffix} {iteration}"),
                ],
                "{:?}",
                log
            );
        }
        let runs: Vec<String> = log.iter().skip(1).step_by(3).cloned().collect();
        let expected: Vec<Vec<String>> = ["warmup-0", "0", "1"]
            .iter()
            .map(|iteration| vec![format!("A {iteration}"), format!("B {iteration}")])
            .collect();
        assert_eq!(sorted_rounds(&runs, 2), expected);
    }
}

/// Parameter values are interleaved like separate commands.
#[test]
fn interleaves_parameter_values() {
    let log = interleaved_log(true, &["--runs=2", "-L", "x", "1,2,3", "log:X{x}"]);
    let expected: Vec<Vec<String>> = ["0", "1"]
        .iter()
        .map(|iteration| {
            (1..=3)
                .map(|value| format!("X{value} {iteration}"))
                .collect()
        })
        .collect();
    assert_eq!(sorted_rounds(&log, 3), expected);
}

/// A single run per command is a single round.
#[test]
fn interleaves_single_runs() {
    let log = interleaved_log(true, &["--runs=1", "log:A", "log:B"]);
    assert_eq!(sorted_rounds(&log, 2), [["A 0", "B 0"]]);
}

/// With a single command, interleaving changes nothing.
#[test]
fn interleaving_a_single_command_keeps_the_sequential_order() {
    let args = [
        "--runs=3",
        "--warmup=2",
        "--prepare",
        "log:prepare",
        "--conclude",
        "log:conclude",
        "log:A",
    ];
    assert_eq!(interleaved_log(true, &args), interleaved_log(false, &args));
}
