mod common;
use common::{hyperfine, hyperfine_raw_command};

use assert_cmd::assert::OutputAssertExt;
use insta_cmd::assert_cmd_snapshot;
use predicates::prelude::*;

/// Platform-specific I/O utility.
/// - On Unix-like systems, defaults to `cat`.
/// - On Windows, uses `findstr` as an alternative.
///   See: <https://superuser.com/questions/853580/real-windows-equivalent-to-cat-stdin>
const STDIN_READ_COMMAND: &str = if cfg!(windows) { "findstr x*" } else { "cat" };

pub fn hyperfine_debug() -> std::process::Command {
    let mut cmd = hyperfine_raw_command();
    cmd.arg("--debug-mode");
    cmd
}

fn snapshot_settings() -> insta::Settings {
    let mut settings = insta::Settings::clone_current();
    // Ignore trailing report padding while preserving indentation and internal spacing.
    settings.add_filter(r"(?m)[ \t]+$", "");
    settings
}

fn json_snapshot_settings() -> insta::Settings {
    let mut settings = snapshot_settings();
    for field in [
        "hyperfine_version",
        "start_time",
        "os",
        "architecture",
        "kernel",
        "cpu",
    ] {
        settings.add_filter(
            &format!(r#"("{field}": ")[^"]+(")"#),
            format!(r#"${{1}}[{field}]$2"#),
        );
    }
    // The host's CPU count and the path of the hyperfine binary vary.
    settings.add_filter(r#"("logical_cpus": )\d+"#, "${1}[logical_cpus]");
    settings.add_filter(r#"("arguments": \[\n\s*")[^"]+(")"#, "${1}[hyperfine]$2");
    settings
}

#[test]
fn runs_successfully() {
    hyperfine()
        .arg("--runs=2")
        .arg("echo dummy benchmark")
        .assert()
        .success();
}

#[test]
fn rejects_removed_reference_option_with_migration_guidance() {
    for args in [
        vec!["--reference", "echo reference", "echo comparison"],
        vec!["echo comparison", "--reference=echo reference"],
        vec!["--reference", "echo reference"],
        vec!["--reference"],
    ] {
        hyperfine()
            .args(args)
            .assert()
            .code(2)
            .stdout("")
            .stderr(predicate::str::contains(
            "The --reference option has been removed. Put your reference command first instead.",
        ));
    }
}

#[test]
fn one_run_is_supported() {
    hyperfine()
        .arg("--runs=1")
        .arg("echo dummy benchmark")
        .assert()
        .success();
}

#[test]
fn environment_basic_usage() {
    let command = if cfg!(windows) {
        "echo %HYPERFINE_TEST%"
    } else {
        "echo \"$HYPERFINE_TEST\""
    };
    hyperfine()
        .args(["--shell=default", "--runs=1", "--show-output"])
        .arg("--command-name=env-test")
        .args(["--env", r#"HYPERFINE_TEST="hello, world""#])
        .arg(command)
        .assert()
        .success()
        .stdout(predicate::str::contains("hello, world"));
}

#[test]
fn environment_parameter_expansion() {
    let command = if cfg!(windows) {
        "echo %HYPERFINE_TEST%"
    } else {
        "echo \"$HYPERFINE_TEST\""
    };
    hyperfine()
        .args(["--shell=default", "--runs=1", "--show-output"])
        .arg("--command-name=env-test")
        .args(["-P", "value", "1", "2"])
        .args(["--env", "HYPERFINE_TEST=hello-{value}"])
        .arg(command)
        .assert()
        .success()
        .stdout(predicate::str::contains("hello-1"))
        .stdout(predicate::str::contains("hello-2"));
}

#[test]
fn rejects_invalid_environment() {
    hyperfine()
        .args(["--env", "OMP_NUM_THREADS"])
        .arg("my_command")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Invalid value 'OMP_NUM_THREADS' for '--env': expected an assignment like NAME=value or NAME=\"quoted value\".",
        ));
}

#[test]
fn requires_explicit_shell_for_environment_assignments() {
    // Without an explicit shell choice, report the leading variable assignment.
    hyperfine()
        .args(["--runs=1", "SOME_ENV_VAR=$HOME my_command"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "starts with a variable assignment",
        ));
}

/// Regression test: hyperfine must not panic when writing to a closed
/// stdout pipe (e.g. `hyperfine ... | head -n 1` or a downstream process
/// that terminates early). A `BrokenPipe` error should result in a quiet
/// exit with code 0 instead of a `println!` panic.
#[test]
fn exits_quietly_when_stdout_is_closed() {
    use std::process::Stdio;

    for args in [
        vec!["--runs=1", "echo dummy benchmark"],
        vec!["--runs=1", "--export-json=-", "echo dummy benchmark"],
        vec!["--runs=1", "echo dummy benchmark", "echo second benchmark"],
    ] {
        // A pipe whose read end has been closed before hyperfine is even
        // started: every write to it will fail with `BrokenPipe`.
        let (reader, writer) = std::io::pipe().expect("failed to create pipe");
        drop(reader);

        let output = hyperfine_raw_command()
            .args(&args)
            .stdout(writer)
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to spawn hyperfine")
            .wait_with_output()
            .expect("failed to wait for hyperfine");
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert!(
            !stderr.contains("panicked"),
            "hyperfine panicked while writing to a closed pipe:\n{}",
            stderr
        );
        assert!(
            output.status.success(),
            "hyperfine did not exit cleanly; stderr:\n{}",
            stderr
        );
    }
}

#[test]
fn fails_with_zero_runs() {
    for option in ["--runs", "--min-runs", "--max-runs"] {
        hyperfine()
            .arg(option)
            .arg("0")
            .arg("echo dummy benchmark")
            .assert()
            .code(2)
            .stderr(predicate::str::contains(format!(
                "invalid value '0' for '{option} <NUM>'"
            )));
    }
}

#[test]
fn min_runs_of_one_still_performs_one_run() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--style=basic")
        .arg("--metrics=time_wall_clock")
        .arg("--min-runs=1")
        .arg("--warmup=0")
        .arg("sleep 4"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Benchmark 1: sleep 4 (1 run)
                   Value
      Wall Time    4.000 s


    ----- stderr -----
    ");
}

#[test]
fn can_run_commands_without_a_shell() {
    hyperfine()
        .arg("--runs=1")
        .arg("--show-output")
        .arg("--shell=none")
        .arg("echo \"hello world\" argument2")
        .assert()
        .success()
        .stdout(predicate::str::contains("hello world argument2"));
}

/// Outliers that shift the mean noticeably are reported with their effect.
#[cfg(unix)]
#[test]
fn warns_about_outliers_that_shift_the_mean() {
    // Every seventh run, starting with the fourth, is ten times slower.
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("spiky.sh");
    std::fs::write(
        &script,
        "if [ $((HYPERFINE_ITERATION % 7)) -eq 3 ]; then sleep 0.1; else sleep 0.01; fi\n",
    )
    .unwrap();

    hyperfine()
        .args(["--runs=14", "--metrics=time_wall_clock"])
        .arg(format!("sh '{}'", script.display()))
        .assert()
        .success()
        .stderr(
            predicate::str::is_match(
                "2 of 14 runs were statistical outliers; they raise the mean by [0-9]+%",
            )
            .unwrap(),
        );
}

/// The warning about peak memory too small to measure on Linux counts the
/// affected runs instead of blaming the mean of all runs.
#[cfg(target_os = "linux")]
#[test]
fn warns_about_runs_with_unreliable_peak_memory() {
    // dd touches only the part of its 100 MiB buffer that it reads into, so
    // the first run, which reads /dev/null, stays below hyperfine's own peak,
    // and the others, which read /dev/zero, go far above it.
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input");
    let input = input.display();

    hyperfine()
        .args(["--runs=3", "--metrics=time_wall_clock,memory_peak_resident"])
        .arg(format!(
            "--prepare=if [ -e '{input}' ]; then ln -sf /dev/zero '{input}'; \
             else ln -s /dev/null '{input}'; fi"
        ))
        .arg(format!("dd if='{input}' of=/dev/null bs=100M count=1"))
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "1 of 3 runs had a peak memory at or below hyperfine's own.",
        ));
}

#[test]
fn fails_with_wrong_number_of_command_name_arguments() {
    hyperfine()
        .arg("--command-name=a")
        .arg("--command-name=b")
        .arg("echo a")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Too many --command-name options"));
}

#[test]
fn fails_with_wrong_number_of_prepare_options() {
    hyperfine()
        .arg("--runs=1")
        .arg("--prepare=echo a")
        .arg("--prepare=echo b")
        .arg("echo a")
        .arg("echo b")
        .assert()
        .success();

    hyperfine()
        .arg("--runs=1")
        .arg("--prepare=echo ref")
        .arg("--prepare=echo a")
        .arg("--prepare=echo b")
        .arg("echo ref")
        .arg("echo a")
        .arg("echo b")
        .assert()
        .success();

    hyperfine()
        .arg("--runs=1")
        .arg("--prepare=echo a")
        .arg("--prepare=echo b")
        .arg("echo a")
        .arg("echo b")
        .arg("echo c")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "The '--prepare' option has to be provided",
        ));

    hyperfine()
        .arg("--runs=1")
        .arg("--prepare=echo a")
        .arg("--prepare=echo b")
        .arg("echo ref")
        .arg("echo a")
        .arg("echo b")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "The '--prepare' option has to be provided",
        ));
}

#[test]
fn fails_with_wrong_number_of_conclude_options() {
    hyperfine()
        .arg("--runs=1")
        .arg("--conclude=echo a")
        .arg("--conclude=echo b")
        .arg("echo a")
        .arg("echo b")
        .assert()
        .success();

    hyperfine()
        .arg("--runs=1")
        .arg("--conclude=echo ref")
        .arg("--conclude=echo a")
        .arg("--conclude=echo b")
        .arg("echo ref")
        .arg("echo a")
        .arg("echo b")
        .assert()
        .success();

    hyperfine()
        .arg("--runs=1")
        .arg("--conclude=echo a")
        .arg("--conclude=echo b")
        .arg("echo a")
        .arg("echo b")
        .arg("echo c")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "The '--conclude' option has to be provided",
        ));

    hyperfine()
        .arg("--runs=1")
        .arg("--conclude=echo a")
        .arg("--conclude=echo b")
        .arg("echo ref")
        .arg("echo a")
        .arg("echo b")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "The '--conclude' option has to be provided",
        ));
}

#[test]
fn fails_with_duplicate_parameter_names() {
    hyperfine()
        .arg("--parameter-list")
        .arg("x")
        .arg("1,2,3")
        .arg("--parameter-list")
        .arg("x")
        .arg("a,b,c")
        .arg("echo test")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Duplicate parameter names: x"));
}

#[test]
fn requires_explicit_shell_for_shell_syntax() {
    let directory = tempfile::tempdir().unwrap();

    let assert = hyperfine()
        .current_dir(directory.path())
        .arg("rm -rf cache/ && ./my_command")
        .assert()
        .failure();

    insta::assert_snapshot!(String::from_utf8_lossy(&assert.get_output().stderr), @"
    Error: Command 'rm -rf cache/ && ./my_command' contains unquoted shell syntax ('&&').
    Explicitly choose how to execute it:
      -S / --shell=default  Interpret shell syntax.
      -N / --shell=none     Run directly, passing '&&' as a literal argument.
    ");

    hyperfine()
        .arg("--show-output")
        .arg("--command-name=benchmark")
        .args(["--shell=default", "--runs=1", "echo before && echo after"])
        .assert()
        .success()
        .stdout(predicate::str::contains("before"))
        .stdout(predicate::str::contains("after"))
        .stdout(predicate::str::contains("&&").not());

    hyperfine()
        .arg("--show-output")
        .arg("--command-name=benchmark")
        .args(["--shell=none", "--runs=1", "echo before && echo after"])
        .assert()
        .success()
        .stdout(predicate::str::contains("before && echo after"));
}

/// Attached operators and expansions would run literally, so they need an
/// explicit choice, while explicit shells keep interpreting their command.
#[test]
fn requires_explicit_shell_for_attached_operators_and_expansions() {
    let expansion = if cfg!(windows) {
        "%HYPERFINE_TEST%"
    } else {
        "$HYPERFINE_TEST"
    };
    for (command, message) in [
        (
            "echo hi>out".to_owned(),
            "contains unquoted shell syntax ('hi>out')".to_owned(),
        ),
        (
            format!("echo {expansion}"),
            format!("contains a shell expansion ('{expansion}')"),
        ),
    ] {
        // cmd.exe keeps undefined variables as typed, so define it.
        hyperfine()
            .args(["--runs=1", "--env=HYPERFINE_TEST=x", &command])
            .assert()
            .failure()
            .stderr(predicate::str::contains(message))
            .stderr(predicate::str::contains("-N / --shell=none"));
    }

    // An explicit shell interprets its own command string.
    let command = if cfg!(windows) {
        "cmd /c echo %HYPERFINE_TEST% >NUL & echo %HYPERFINE_TEST%"
    } else {
        r#"sh -c "echo $HYPERFINE_TEST >/dev/null; echo $HYPERFINE_TEST""#
    };
    hyperfine()
        .args(["--runs=1", "--show-output", "--command-name=explicit"])
        .args(["--env", "HYPERFINE_TEST=expanded", command])
        .assert()
        .success()
        .stdout(predicate::str::contains("expanded"))
        .stdout(predicate::str::contains("HYPERFINE_TEST").not());
}

/// On Windows, `%NAME%` is an expansion only if NAME is defined for the
/// command, in hyperfine's environment or by the command's `--env`, because
/// cmd.exe keeps undefined ones as typed.
#[cfg(windows)]
#[test]
fn rejects_only_expansions_of_defined_variables_on_windows() {
    // Inherited and per-command variables, referenced in any case.
    for (args, word) in [
        (
            vec!["findstr /L x %hyperfine_inherited%"],
            "%hyperfine_inherited%",
        ),
        (
            vec!["--env=HYPERFINE_OWN=x", "findstr /L x %Hyperfine_Own%"],
            "%Hyperfine_Own%",
        ),
    ] {
        hyperfine()
            .env("HYPERFINE_INHERITED", "x")
            .arg("--runs=1")
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains(format!(
                "contains a shell expansion ('{word}')"
            )));
    }

    // Variables that are undefined for the command run without a shell; they
    // make findstr fail on the literal file name.
    hyperfine()
        .env_remove("A")
        .env_remove("h")
        .args(["--runs=1", "-i"])
        .args(["--env=A=x", "findstr /L x %h%"])
        .args(["--env=B=x", "findstr /L x %A%"])
        .assert()
        .success();
}

/// With -N, shell syntax is passed on literally.
#[cfg(unix)]
#[test]
fn passes_shell_syntax_literally_with_explicit_no_shell() {
    hyperfine()
        .args(["-N", "--runs=1", "--show-output", "echo $HOME 2>&1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("$HOME 2>&1"));
}

/// A failing command with syntax that ran literally gets a hint to use -S.
#[cfg(unix)]
#[test]
fn suggests_a_shell_when_shell_syntax_ran_literally() {
    // A glob that ls received literally.
    hyperfine()
        .args(["--runs=1", "ls nonexistent-*.txt"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "It contains shell syntax ('nonexistent-*.txt') that was passed on literally \
             without a shell. Use '-S'/'--shell=default' to interpret it.",
        ))
        .stderr(predicate::str::contains("--ignore-failure").not());

    // A program name that includes an operator.
    hyperfine()
        .args(["-N", "--runs=1", "true;false"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Failed to run command 'true;false': No such file or directory",
        ))
        .stderr(predicate::str::contains("Use '-S'/'--shell=default'"));
}

/// A cmd.exe builtin can't run without a shell, so its failure suggests -S.
#[cfg(windows)]
#[test]
fn suggests_a_shell_for_cmd_builtins() {
    // Unlike dir, which MSYS2 and Git for Windows also ship as a program, ver
    // exists only as a builtin.
    hyperfine()
        .args(["--runs=1", "ver"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("It runs a cmd.exe builtin"));
}

/// On Windows, the program gets the rest of the line, so a path with
/// backslashes works without quotes (#796), also in `--env`.
#[cfg(windows)]
#[test]
fn passes_windows_paths_unchanged() {
    hyperfine()
        .args([
            "--runs=1",
            r"findstr /L part ..\tests\example_input_file.txt",
        ])
        .assert()
        .success();

    hyperfine()
        .args(["--runs=1", "-S", r"--env=P=..\tests\example_input_file.txt"])
        .arg("findstr /L part %P%")
        .assert()
        .success();
}

/// Arguments arrive as the C runtime splits the command line. This can't tell
/// passing the line as typed from splitting and quoting it correctly, which
/// `passes_the_rest_of_the_command_line_as_typed` checks.
#[cfg(windows)]
#[test]
fn passes_arguments_as_the_c_runtime_reads_them() {
    let probes = [
        ("'single'", "'single'"),
        (r"C:\back\slash", r"C:\back\slash"),
        ("#hash", "#hash"),
        (r#""a \"b\" c""#, r#"a "b" c"#),
        ("%PATH%", "%PATH%"),
        ("a&b", "a&b"),
        ("x^&y", "x^&y"),
        (r#""""#, ""),
        (r#""C:\q\\""#, r"C:\q\"),
    ];

    // Run hyperfine itself, which records its arguments in its JSON export.
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("export.json");
    let mut command_line = format!(
        r#""{}" --debug-mode --runs 1 --style none --export-json -"#,
        assert_cmd::cargo::cargo_bin!("hyperfine").display()
    );
    for (typed, _) in probes {
        command_line += &format!(" --command-name {typed}");
    }
    command_line += &r#" "sleep 0""#.repeat(probes.len());
    hyperfine()
        .args(["-N", "--runs=1", "--style=none"])
        .arg(format!("--output={}", output.display()))
        .arg(&command_line)
        .assert()
        .success();

    let export: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    let arguments: Vec<&str> = export["metadata"]["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|argument| argument.as_str().unwrap())
        .collect();
    let mut expected = vec![
        "--debug-mode",
        "--runs",
        "1",
        "--style",
        "none",
        "--export-json",
        "-",
    ];
    for (_, value) in probes {
        expected.extend(["--command-name", value]);
    }
    expected.extend(vec!["sleep 0"; probes.len()]);
    assert_eq!(arguments[1..], expected);
}

/// The program gets the rest of the line byte for byte. cmd.exe's
/// %CMDCMDLINE% shows the command line it got, which splitting and quoting
/// the arguments would change: the double spaces and the escaped quotes.
#[cfg(windows)]
#[test]
fn passes_the_rest_of_the_command_line_as_typed() {
    let rest = r#"/d /e:on /c echo %CMDCMDLINE%  'a   b'  C:\x\ "q \"r\" s""#;
    let echoed = r#"  'a   b'  C:\x\ "q \"r\" s""#;

    // A variable in the environment would replace the dynamic one.
    hyperfine()
        .env_remove("CMDCMDLINE")
        .args(["-N", "--runs=1", "--style=none", "--output=inherit"])
        .arg(format!("cmd {rest}"))
        .assert()
        .success()
        .stdout(format!("\"cmd\" {rest}{echoed}\r\n"));
}

/// Batch files get their arguments quoted for cmd.exe, so that `%~1` is the
/// argument as the C runtime reads it, not as typed: as typed, cmd.exe would
/// remove the caret.
#[cfg(windows)]
#[test]
fn quotes_arguments_of_batch_files() {
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("probe.cmd");
    std::fs::write(&script, "@echo \"%~1\" \"%~2\"\r\n").unwrap();

    hyperfine()
        .args(["-N", "--runs=1", "--style=none", "--output=inherit"])
        .arg(format!(r#""{}" "a&b" c^&d"#, script.display()))
        .assert()
        .success()
        .stdout("\"a&b\" \"c^&d\"\r\n");
}

#[test]
fn fails_for_unknown_command() {
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Command 'some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577' terminated with non-zero exit code",
        ));
}

#[test]
fn fails_for_unknown_command_without_shell() {
    hyperfine()
        .arg("--shell=none")
        .arg("--runs=1")
        .arg("some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Failed to run command 'some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577'",
        ));
}

#[cfg(unix)]
#[test]
fn fails_for_failing_command_without_shell() {
    hyperfine()
        .arg("--shell=none")
        .arg("--runs=1")
        .arg("--command-name=named benchmark")
        .args(["--parameter-list", "status", "0,1"])
        .arg("test {status} -eq 0")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Command 'test 1 -eq 0' terminated with non-zero exit code 1 in the first benchmark run.",
        ))
        .stderr(predicate::str::contains("--ignore-failure"));
}

#[test]
fn fails_for_unknown_setup_command() {
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--setup=some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577")
        .arg("echo test")
        .assert()
        .failure()
        .stderr(predicate::str::contains("The setup command failed:"));
}

#[test]
fn fails_for_unknown_cleanup_command() {
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--cleanup=some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577")
        .arg("echo test")
        .assert()
        .failure()
        .stderr(predicate::str::contains("The cleanup command failed:"));
}

#[test]
fn fails_for_unknown_prepare_command() {
    hyperfine()
        .arg("--shell=default")
        .arg("--prepare=some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577")
        .arg("echo test")
        .assert()
        .failure()
        .stderr(predicate::str::contains("The preparation command failed:"));
}

#[test]
fn fails_for_unknown_conclude_command() {
    hyperfine()
        .arg("--shell=default")
        .arg("--conclude=some-nonexisting-program-b5d9574198b7e4b12a71fa4747c0a577")
        .arg("echo test")
        .assert()
        .failure()
        .stderr(predicate::str::contains("The conclusion command failed:"));
}

#[cfg(unix)]
#[test]
fn can_run_failing_commands_with_ignore_failure_option() {
    hyperfine()
        .arg("false")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Command 'false' terminated with non-zero exit code",
        ));

    hyperfine()
        .arg("--runs=1")
        .arg("--ignore-failure")
        .arg("false")
        .assert()
        .success();
}

#[cfg(unix)]
#[test]
fn can_ignore_specific_exit_codes() {
    // Test that specifying exit code 1 ignores it
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=1")
        .arg("exit 1")
        .assert()
        .success();

    // Test that other exit codes still fail
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=1")
        .arg("exit 2")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Command 'exit 2' terminated with non-zero exit code 2",
        ));
}

#[cfg(unix)]
#[test]
fn can_ignore_multiple_exit_codes() {
    // Test that all specified exit codes are ignored
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=1,2,3")
        .arg("exit 1")
        .assert()
        .success();

    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=1,2,3")
        .arg("exit 2")
        .assert()
        .success();

    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=1,2,3")
        .arg("exit 3")
        .assert()
        .success();

    // Test that other exit codes still fail
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=1,2,3")
        .arg("exit 4")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "Command 'exit 4' terminated with non-zero exit code 4",
        ));
}

#[cfg(unix)]
#[test]
fn ignore_failure_with_all_non_zero() {
    // Test explicit "all-non-zero" mode
    hyperfine()
        .arg("--shell=default")
        .arg("--runs=1")
        .arg("--ignore-failure=all-non-zero")
        .arg("exit 5")
        .assert()
        .success();
}

#[test]
fn shows_output_of_benchmarked_command() {
    hyperfine()
        .arg("--runs=2")
        .arg("--command-name=dummy")
        .arg("--show-output")
        .arg("echo 4fd47015")
        .assert()
        .success()
        .stdout(predicate::str::contains("4fd47015").count(2));
}

#[test]
fn runs_commands_using_user_defined_shell() {
    hyperfine()
        .arg("--runs=1")
        .arg("--show-output")
        .arg("--shell")
        .arg("echo \"custom_shell\" \"--shell-arg\"")
        .arg("--setup=echo setup")
        .arg("--prepare=echo prepare")
        .arg("--conclude=echo conclude")
        .arg("--cleanup=echo cleanup")
        .arg("echo benchmark")
        .assert()
        .success()
        .stdout(predicate::str::contains("custom_shell --shell-arg").count(5))
        .stdout(
            predicate::str::contains("custom_shell --shell-arg -c echo benchmark").or(
                predicate::str::contains("custom_shell --shell-arg /C echo benchmark"),
            ),
        );
}

#[test]
fn can_pass_input_to_command_from_a_file() {
    hyperfine()
        .arg("--runs=1")
        .arg("--input=example_input_file.txt")
        .arg("--show-output")
        .arg(STDIN_READ_COMMAND)
        .assert()
        .success()
        .stdout(predicate::str::contains("This text is part of a file"));
}

#[test]
fn fails_if_invalid_stdin_data_file_provided() {
    hyperfine()
        .arg("--runs=1")
        .arg("--input=example_non_existent_file.txt")
        .arg("--show-output")
        .arg(STDIN_READ_COMMAND)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "The file 'example_non_existent_file.txt' specified as '--input' does not exist",
        ));
}

#[test]
fn returns_mean_time_in_correct_unit() {
    hyperfine_debug()
        .arg("sleep 1.234")
        .assert()
        .success()
        .stdout(predicate::str::is_match(r"Wall Time\s+1\.234 s\s+±").unwrap());

    hyperfine_debug()
        .arg("sleep 0.123")
        .assert()
        .success()
        .stdout(predicate::str::is_match(r"Wall Time\s+123\.0 ms\s+±").unwrap());

    hyperfine_debug()
        .arg("--metrics=time_wall_clock:ms")
        .arg("sleep 1.234")
        .assert()
        .success()
        .stdout(predicate::str::is_match(r"Wall Time\s+1234\.0 ms\s+±").unwrap());

    hyperfine_debug()
        .arg("--metrics=time_wall_clock:us")
        .arg("sleep 1.234")
        .assert()
        .success()
        .stdout(predicate::str::is_match(r"Wall Time\s+1234000\.0 µs\s+±").unwrap());
}

#[test]
fn performs_ten_runs_for_slow_commands() {
    hyperfine_debug()
        .arg("sleep 0.5")
        .assert()
        .success()
        .stdout(predicate::str::contains("10 runs"));
}

#[test]
fn performs_three_seconds_of_benchmarking_for_fast_commands() {
    hyperfine_debug()
        .arg("sleep 0.01")
        .assert()
        .success()
        .stdout(predicate::str::contains("300 runs"));
}

#[test]
fn takes_shell_spawning_time_into_account_for_computing_number_of_runs() {
    hyperfine_debug()
        .arg("--shell=sleep 0.02")
        .arg("sleep 0.01")
        .assert()
        .success()
        .stdout(predicate::str::contains("100 runs"));
}

#[test]
fn takes_preparation_command_into_account_for_computing_number_of_runs() {
    hyperfine_debug()
        .arg("--prepare=sleep 0.02")
        .arg("sleep 0.01")
        .assert()
        .success()
        .stdout(predicate::str::contains("100 runs"));

    // Shell overhead needs to be added to both the prepare command and the actual command,
    // leading to a total benchmark time of (prepare + shell + cmd + shell = 0.1 s)
    hyperfine_debug()
        .arg("--shell=sleep 0.01")
        .arg("--prepare=sleep 0.03")
        .arg("sleep 0.05")
        .assert()
        .success()
        .stdout(predicate::str::contains("30 runs"));
}

#[test]
fn takes_conclusion_command_into_account_for_computing_number_of_runs() {
    hyperfine_debug()
        .arg("--conclude=sleep 0.02")
        .arg("sleep 0.01")
        .assert()
        .success()
        .stdout(predicate::str::contains("100 runs"));

    // Shell overhead needs to be added to both the conclude command and the actual command,
    // leading to a total benchmark time of (cmd + shell + conclude + shell = 0.1 s)
    hyperfine_debug()
        .arg("--shell=sleep 0.01")
        .arg("--conclude=sleep 0.03")
        .arg("sleep 0.05")
        .assert()
        .success()
        .stdout(predicate::str::contains("30 runs"));
}

#[test]
fn takes_both_preparation_and_conclusion_command_into_account_for_computing_number_of_runs() {
    hyperfine_debug()
        .arg("--prepare=sleep 0.01")
        .arg("--conclude=sleep 0.01")
        .arg("sleep 0.01")
        .assert()
        .success()
        .stdout(predicate::str::contains("100 runs"));

    // Shell overhead needs to be added to both the prepare, conclude and the actual command,
    // leading to a total benchmark time of (prepare + shell + cmd + shell + conclude + shell = 0.1 s)
    hyperfine_debug()
        .arg("--shell=sleep 0.01")
        .arg("--prepare=sleep 0.01")
        .arg("--conclude=sleep 0.01")
        .arg("sleep 0.05")
        .assert()
        .success()
        .stdout(predicate::str::contains("30 runs"));
}

#[test]
fn secondary_metrics_include_factors_for_large_changes() {
    // Mock CPU time is zero; secondary wall time still gets ratio annotations.
    let output = hyperfine_debug()
        .args([
            "--metrics=time_cpu,time_wall_clock",
            "--style=basic",
            "--runs=2",
            "sleep 1",
            "sleep 10",
            "sleep 0.1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("+900.0%"), "{}", stdout);
    assert!(stdout.contains("-90.0%"), "{}", stdout);
    assert!(stdout.contains("+900.0%  (10.0x slower)"), "{}", stdout);
    assert!(stdout.contains("-90.0%  (10.0x faster)"), "{}", stdout);
}

#[test]
fn shows_multiple_metrics_relative_to_first_command() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--style=basic")
        .arg("--metrics=time_wall_clock:ms,time_user:us,memory_peak_resident:MiB")
        .arg("sleep 0.0817")
        .arg("sleep 0.6155")
        .arg("sleep 0.1707"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Benchmark 1: sleep 0.0817 (36 runs)
                    mean     ±       σ          min     …     max
      Wall Time     81.7 ms  ±     0.0 ms      81.7 ms  …    81.7 ms
      User time      0.0 µs  ±     0.0 µs       0.0 µs  …     0.0 µs
      Memory         0.0 MiB ±     0.0 MiB      0.0 MiB …     0.0 MiB

    Benchmark 2: sleep 0.6155 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time    615.5 ms  ±     0.0 ms     615.5 ms  …   615.5 ms          +653.4%  (7.5x slower)
      User time      0.0 µs  ±     0.0 µs       0.0 µs  …     0.0 µs                0
      Memory         0.0 MiB ±     0.0 MiB      0.0 MiB …     0.0 MiB               0
      Δ: change of the mean vs. the first command [95% CI]; colored if significant (Welch's t-test, p < 0.05)

    Benchmark 3: sleep 0.1707 (17 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time    170.7 ms  ±     0.0 ms     170.7 ms  …   170.7 ms          +108.9%  (2.1x slower)
      User time      0.0 µs  ±     0.0 µs       0.0 µs  …     0.0 µs                0
      Memory         0.0 MiB ±     0.0 MiB      0.0 MiB …     0.0 MiB               0


    ----- stderr -----
    ");
}

#[test]
fn shows_benchmark_comparison_with_same_time() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--metrics=time_wall_clock,memory_peak_resident")
        .arg("--style=basic")
        .arg("--command-name=A")
        .arg("--command-name=B")
        .arg("sleep 1.0")
        .arg("sleep 1.0")
        .arg("sleep 2.0")
        .arg("sleep 1000.0"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Benchmark 1: A (10 runs)
                    mean     ±       σ          min     …     max
      Wall Time    1.000 s   ±   0.000 s      1.000 s   …   1.000 s
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B

    Benchmark 2: B (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time    1.000 s   ±   0.000 s      1.000 s   …   1.000 s              0.0%
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0
      Δ: change of the mean vs. the first command [95% CI]; colored if significant (Welch's t-test, p < 0.05)

    Benchmark 3: sleep 2.0 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time    2.000 s   ±   0.000 s      2.000 s   …   2.000 s           +100.0%  (2.0x slower)
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0

    Benchmark 4: sleep 1000.0 (10 runs)
                     mean     ±       σ           min     …      max          Δ (95% CI)
      Wall Time  1000.000 s   ±   0.000 s    1000.000 s   … 1000.000 s         +99900.0%  (1000.0x slower)
      Memory          0.0 B   ±     0.0 B         0.0 B   …      0.0 B                 0


    ----- stderr -----
    ");
}

#[test]
fn shows_benchmark_comparison_relative_to_reference() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--metrics=time_wall_clock,memory_peak_resident")
        .arg("--style=basic")
        .arg("sleep 2.0")
        .arg("sleep 1.0")
        .arg("sleep 3.0"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Benchmark 1: sleep 2.0 (10 runs)
                    mean     ±       σ          min     …     max
      Wall Time    2.000 s   ±   0.000 s      2.000 s   …   2.000 s
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B

    Benchmark 2: sleep 1.0 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time    1.000 s   ±   0.000 s      1.000 s   …   1.000 s            -50.0%  (2.0x faster)
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0
      Δ: change of the mean vs. the first command [95% CI]; colored if significant (Welch's t-test, p < 0.05)

    Benchmark 3: sleep 3.0 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time    3.000 s   ±   0.000 s      3.000 s   …   3.000 s            +50.0%  (1.5x slower)
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0


    ----- stderr -----
    ");
}

#[test]
fn comparison_and_markup_identify_first_command_as_reference() {
    let _settings = snapshot_settings().bind_to_scope();
    let directory = tempfile::tempdir().unwrap();
    let export_path = directory.path().join("results.md");
    let output = hyperfine_debug()
        .args([
            "--style=basic",
            "--runs=1",
            "--command-name=baseline",
            "--export-markdown",
        ])
        .arg(&export_path)
        .args(["sleep 2", "sleep 1", "sleep 2", "sleep 3"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("Benchmark 1: baseline (1 run)"),
        "{}",
        stdout
    );
    assert!(stdout.contains("-50.0%"), "{}", stdout);
    assert!(stdout.contains("0.0%"), "{}", stdout);
    assert!(stdout.contains("+50.0%"), "{}", stdout);
    let markdown = std::fs::read_to_string(export_path).unwrap();
    insta::assert_snapshot!(markdown, @"
    | Command | Mean Wall Time [s] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `baseline` | 2.000 |  |  |
    | `sleep 1` | 1.000 | -50.0% |  |
    | `sleep 2` | 2.000 | 0.0% |  |
    | `sleep 3` | 3.000 | +50.0% |  |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");

    // Equal zero times show no change.
    let output = hyperfine_debug()
        .args([
            "--style=none",
            "--runs=1",
            "--export-markdown=-",
            "--command-name=baseline",
            "sleep 0",
            "sleep 0",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let markdown = String::from_utf8(output.stdout).unwrap();
    let row = markdown
        .lines()
        .find(|line| line.contains("sleep 0"))
        .unwrap();
    assert!(row.ends_with("| 0 |  |"), "{}", row);
}

/// Only significant changes are colored: green for decreases, red for increases.
#[test]
fn colors_only_significant_changes() {
    let output = hyperfine_debug()
        .args([
            "--style=color",
            "--metrics=time_wall_clock",
            "--runs=2",
            "sleep 2.0",
            "sleep 2.0",
            "sleep 1.0",
            "sleep 3.0",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    let change = |benchmark: usize| {
        let report = stdout.split("Benchmark ").nth(benchmark).unwrap();
        report
            .lines()
            .find(|line| line.contains("Wall Time"))
            .unwrap()
            .to_owned()
    };
    assert!(change(2).contains(" 0.0%"), "{}", stdout);
    assert!(!change(2).contains("\x1b[32m0.0%"), "{}", stdout);
    assert!(!change(2).contains("\x1b[31m0.0%"), "{}", stdout);
    assert!(change(3).contains("\x1b[32m-50.0%"), "{}", stdout);
    assert!(change(4).contains("\x1b[31m+50.0%"), "{}", stdout);
    assert!(
        stdout.contains("colored if significant (Welch's t-test, p < 0.05)"),
        "{}",
        stdout
    );
}

#[test]
fn performs_all_benchmarks_in_parameter_scan() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--metrics=time_wall_clock,memory_peak_resident")
        .arg("--style=basic")
        .arg("--parameter-scan")
        .arg("time")
        .arg("30")
        .arg("45")
        .arg("--parameter-step-size")
        .arg("5")
        .arg("sleep {time}"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Benchmark 1: sleep 30 (10 runs)
                    mean     ±       σ          min     …     max
      Wall Time   30.000 s   ±   0.000 s     30.000 s   …  30.000 s
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B

    Benchmark 2: sleep 35 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time   35.000 s   ±   0.000 s     35.000 s   …  35.000 s            +16.7%
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0
      Δ: change of the mean vs. the first command [95% CI]; colored if significant (Welch's t-test, p < 0.05)

    Benchmark 3: sleep 40 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time   40.000 s   ±   0.000 s     40.000 s   …  40.000 s            +33.3%  (1.3x slower)
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0

    Benchmark 4: sleep 45 (10 runs)
                    mean     ±       σ          min     …     max          Δ (95% CI)
      Wall Time   45.000 s   ±   0.000 s     45.000 s   …  45.000 s            +50.0%  (1.5x slower)
      Memory         0.0 B   ±     0.0 B        0.0 B   …     0.0 B                 0


    ----- stderr -----
    ");
}

#[test]
fn rejects_negative_parameter_steps() {
    for step in ["-1", "-1.0"] {
        hyperfine()
            .args(["--parameter-scan", "n", "0", "1"])
            .arg(format!("--parameter-step-size={step}"))
            .arg("echo {n}")
            .assert()
            .code(1)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains(
                "Parameter step size must be positive",
            ));
    }
}

#[cfg(unix)]
#[test]
fn preserves_input_order_with_parameterized_prepare() {
    let directory = tempfile::tempdir().unwrap();
    let csv_path = directory.path().join("results.csv");
    let json_path = directory.path().join("results.json");
    let output = hyperfine_raw_command()
        .args([
            "--style=basic",
            "--shell=none",
            "--runs=1",
            "-L",
            "delay",
            "0.2,0.4,0.6",
            "--prepare",
            "sleep {delay}",
            "--export-csv",
        ])
        .arg(&csv_path)
        .arg("--export-json")
        .arg(&json_path)
        .arg("echo a")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.matches("Benchmark ").count(), 3);
    for (number, delay) in ["0.2", "0.4", "0.6"].iter().enumerate() {
        assert!(
            stdout.contains(&format!(
                "Benchmark {}: echo a (delay = {}) (1 run)",
                number + 1,
                delay
            )),
            "{}",
            stdout
        );
    }
    assert!(
        !stdout
            .split("Benchmark 2")
            .next()
            .unwrap()
            .contains("Change"),
        "{}",
        stdout
    );
    assert!(!stdout.contains("Change vs #1"));

    let mut csv = csv::Reader::from_path(csv_path).unwrap();
    assert!(csv
        .headers()
        .unwrap()
        .iter()
        .any(|header| header == "parameter_delay"));
    assert_eq!(
        csv.records().collect::<Result<Vec<_>, _>>().unwrap().len(),
        3
    );
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(json_path).unwrap()).unwrap();
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(
        results
            .iter()
            .map(|result| result["parameters"]["delay"]["value"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["0.2", "0.4", "0.6"]
    );
}

#[test]
fn rejects_invalid_metric_before_export_or_setup() {
    let directory = tempfile::tempdir().unwrap();
    let export_path = directory.path().join("results.csv");
    let marker_path = directory.path().join("setup-ran");
    std::fs::write(&export_path, "previous contents").unwrap();

    hyperfine()
        .args([
            "--metrics=memory_peak_resident:ms",
            "-P",
            "secs",
            "2",
            "3",
            "--setup",
        ])
        .arg(format!("echo touched > \"{}\"", marker_path.display()))
        .arg("--export-csv")
        .arg(&export_path)
        .arg("sleep {secs}")
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "Unit 'ms' is not valid for metric 'memory_peak_resident'",
        ));
    assert_eq!(
        std::fs::read_to_string(export_path).unwrap(),
        "previous contents"
    );
    assert!(!marker_path.exists());
}

#[cfg(unix)]
#[test]
fn intermediate_markdown_retains_completed_reference() {
    let directory = tempfile::tempdir().unwrap();
    let export_path = directory.path().join("results.md");
    hyperfine()
        .args([
            "--style=none",
            "--shell=none",
            "--runs=1",
            "-L",
            "delay",
            "0.01,0.02,0.03",
            "--prepare",
            "true",
            "--prepare",
            "false",
            "--prepare",
            "true",
            "--export-markdown",
        ])
        .arg(&export_path)
        .arg("sleep {delay}")
        .assert()
        .failure();
    let markdown = std::fs::read_to_string(export_path).unwrap();
    let row = markdown
        .lines()
        .find(|line| line.contains("sleep 0.01"))
        .unwrap();
    assert!(row.ends_with("|  |  |"), "{}", row);
}

#[test]
fn markdown_export_uses_first_parameterized_benchmark_as_reference() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .args([
            "--style=none",
            "--runs=1",
            "--export-markdown=-",
            "-P",
            "x",
            "1",
            "3",
            "--command-name",
            "case-{x}",
            "sleep {x}",
        ]), @"
    success: true
    exit_code: 0
    ----- stdout -----

    | Command | Mean Wall Time [s] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `case-1` | 1.000 |  |  |
    | `case-2` | 2.000 | +100.0% |  |
    | `case-3` | 3.000 | +200.0% |  |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.


    ----- stderr -----
    ");
}

#[test]
fn intermediate_results_are_not_exported_to_stdout() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--style=none") // To only see the Markdown export on stdout
        .arg("--export-markdown")
        .arg("-")
        .arg("sleep 1")
        .arg("sleep 2"), @"
    success: true
    exit_code: 0
    ----- stdout -----

    | Command | Mean Wall Time [s] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `sleep 1` | 1.000 ± 0.000 |  |  |
    | `sleep 2` | 2.000 ± 0.000 | +100.0% | (2.0x slower) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.


    ----- stderr -----
    ");
}

#[test]
#[cfg(unix)]
fn exports_intermediate_results_to_file() {
    use tempfile::tempdir;

    let tempdir = tempdir().unwrap();
    let export_path = tempdir.path().join("results.md");

    hyperfine()
        .arg("--runs=1")
        .arg("--export-markdown")
        .arg(&export_path)
        .arg("true")
        .arg("false")
        .assert()
        .failure();

    let contents = std::fs::read_to_string(export_path).unwrap();
    assert!(contents.contains("true"));
}

#[test]
fn invalid_command_options_preserve_export_files() {
    use tempfile::tempdir;

    for (option, values) in [
        ("--prepare", ["echo first", "echo second"]),
        ("--conclude", ["echo first", "echo second"]),
        ("--output", ["null", "pipe"]),
    ] {
        let directory = tempdir().unwrap();
        let existing_export = directory.path().join("previous.json");
        let new_export = directory.path().join("new.csv");
        let previous_results =
            b"{\"results\":[{\"command\":\"previous benchmark\",\"mean\":1.0}]}\n";
        std::fs::write(&existing_export, previous_results).unwrap();

        hyperfine()
            .arg("--runs=1")
            .arg("--export-json")
            .arg(&existing_export)
            .arg("--export-csv")
            .arg(&new_export)
            .args([option, values[0], option, values[1]])
            .arg("echo benchmark")
            .assert()
            .failure()
            .stderr(predicate::str::contains(format!(
                "The '{option}' option has to be provided just once or N times"
            )));

        assert_eq!(
            std::fs::read(&existing_export).unwrap(),
            previous_results,
            "{option} validation must preserve previous results"
        );
        assert!(
            !new_export.exists(),
            "{} validation must not create export files",
            option
        );
    }
}

#[test]
fn markdown_export_preserves_backticks_and_pipes_in_command_names() {
    let _settings = snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug()
        .arg("--style=none")
        .arg("--export-markdown=-")
        .arg("--command-name=echo `uname` | cat")
        .arg("sleep 1"), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    | Command | Mean Wall Time [s] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `` echo `uname` \| cat `` | 1.000 ± 0.000 |  |  |


    ----- stderr -----
    ");
}

#[test]
fn unused_parameters_are_shown_in_benchmark_name() {
    hyperfine()
        .arg("--runs=2")
        .arg("--parameter-list")
        .arg("branch")
        .arg("master,feature")
        .arg("echo test")
        .assert()
        .success()
        .stdout(
            predicate::str::contains("echo test (branch = master)")
                .and(predicate::str::contains("echo test (branch = feature)")),
        );
}

#[cfg(windows)]
#[test]
fn windows_quote_args() {
    hyperfine()
        .arg("--shell=default")
        .arg("more \"example_input_file.txt\"")
        .assert()
        .success();
}

#[cfg(windows)]
#[test]
fn windows_quote_before_quote_args() {
    hyperfine()
        .arg("--shell=default")
        .arg("dir \"..\\src\\\" \"..\\tests\\\"")
        .assert()
        .success();
}

#[test]
fn hyperfine_iteration_env_var_in_prepare_and_conclude_commands() {
    let tempdir = tempfile::tempdir().unwrap();
    let output_path = tempdir.path().join("iteration output.txt");
    let iteration = if cfg!(windows) {
        "%HYPERFINE_ITERATION%"
    } else {
        "$HYPERFINE_ITERATION"
    };
    let command = |phase| format!(r#"echo {phase}:{iteration} >> "iteration output.txt""#);

    hyperfine()
        .arg("--shell=default")
        .current_dir(tempdir.path())
        .arg("--runs=2")
        .arg("--warmup=1")
        .arg("--prepare")
        .arg(command("prepare"))
        .arg(command("benchmark"))
        .arg("--conclude")
        .arg(command("conclude"))
        .assert()
        .success();

    let contents = std::fs::read_to_string(output_path).unwrap();
    // cmd.exe's echo includes the space before the redirection operator.
    let lines: Vec<&str> = contents.lines().map(str::trim_end).collect();
    assert_eq!(
        lines,
        [
            "prepare:warmup-0",
            "benchmark:warmup-0",
            "conclude:warmup-0",
            "prepare:0",
            "benchmark:0",
            "conclude:0",
            "prepare:1",
            "benchmark:1",
            "conclude:1",
        ]
    );
}

/// Run a short benchmark with the given metrics and return the hardware
/// counters recorded for its runs, or `None` if a selected counter is
/// unavailable on this host.
#[cfg(target_os = "linux")]
fn exported_counters(metrics: &str) -> Option<Vec<String>> {
    const COUNTERS: [&str; 5] = [
        "cpu_cycles",
        "instructions",
        "cache_references",
        "cache_misses",
        "branch_misses",
    ];

    // Benchmark a trivial command, exporting its runs as JSON on stdout.
    let output = hyperfine()
        .args(["--runs=2", "--style=none", "--export-json=-"])
        .arg(format!("--metrics={metrics}"))
        .arg("echo")
        .output()
        .unwrap();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("is unavailable"), "{}", stderr);
        return None;
    }

    // Collect the counter names that any run recorded.
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut counters: Vec<String> = json["results"][0]["measurements"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|run| run.as_object().unwrap().keys())
        .filter(|key| COUNTERS.contains(&key.as_str()))
        .cloned()
        .collect();
    counters.sort();
    counters.dedup();
    Some(counters)
}

/// Runs count only the selected hardware counters, so unselected ones cannot perturb them.
#[cfg(target_os = "linux")]
#[test]
fn counts_only_selected_hardware_counters() {
    assert_eq!(exported_counters("time_wall_clock"), Some(vec![]));
    if let Some(counters) = exported_counters("instructions") {
        assert_eq!(counters, ["instructions"]);
    }
}

#[test]
fn json_export_basic() {
    let _settings = json_snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug().args([
        "--style=none",
        "--export-json=-",
        "--runs=2",
        "--warmup=1",
        "--command-name=one second",
        "sleep 1",
        "--command-name=sleep 2",
        "sleep 2",
    ]));
}

#[test]
fn json_export_single_run() {
    // Make sure that the standard deviation is set to `null`
    let _settings = json_snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug().args([
        "--style=none",
        "--export-json=-",
        "--runs=1",
        "sleep 1",
    ]));
}

#[test]
fn json_export_parameterized_with_reference() {
    let _settings = json_snapshot_settings().bind_to_scope();
    assert_cmd_snapshot!(hyperfine_debug().args([
        "--style=none",
        "--export-json=-",
        "--runs=2",
        "-L",
        "duration",
        "1,2",
        "--command-name=sleep for {duration} seconds",
        "sleep {duration}",
    ]));
}

/// --interleave can't keep --setup and --cleanup around one command's runs.
#[test]
fn interleave_conflicts_with_setup_and_cleanup() {
    for option in ["--setup", "--cleanup"] {
        hyperfine()
            .args(["--interleave", option, "echo", "echo a"])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("cannot be used with"));
    }
}

/// Interleaved commands all perform as many runs as the slowest one needs.
#[test]
fn interleaved_commands_perform_the_slowest_commands_run_count() {
    for (args, runs) in [(&[][..], "30 runs"), (&["--min-runs=50"][..], "50 runs")] {
        let output = hyperfine_debug()
            .args(["--interleave", "--style=basic", "--metrics=time_wall_clock"])
            .args(args)
            .args(["sleep 0.01", "sleep 0.1"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.matches(runs).count(), 2, "{}", stdout);
    }
}

/// With fixed run counts, interleaving changes only the order of runs, so
/// reports and exports stay the same.
#[test]
fn interleaving_keeps_reports_and_exports() {
    for args in [
        &["sleep 1", "sleep 2", "sleep 1.5"][..],
        &["-P", "x", "1", "3", "sleep {x}"][..],
    ] {
        let run = |interleave: bool| {
            let mut command = hyperfine_debug();
            if interleave {
                command.arg("--interleave");
            }
            let output = command
                .args(["--style=basic", "--runs=3", "--warmup=1"])
                .args(["--export-markdown=-", "--export-json=-"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{:?}", output);
            // Only the JSON start time and arguments differ.
            let stdout = String::from_utf8(output.stdout).unwrap();
            stdout
                .lines()
                .filter(|line| !line.contains("\"start_time\""))
                .filter(|line| line.trim() != "\"--interleave\",")
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(run(true), run(false));
    }
}

/// File exports contain every result, in input order.
#[test]
fn interleaved_results_are_exported_to_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("results.json");
    hyperfine_debug()
        .args(["--interleave", "--style=none", "--runs=2", "--export-json"])
        .arg(&path)
        .args(["sleep 3", "sleep 1", "sleep 2"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let commands: Vec<&str> = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["command"].as_str().unwrap())
        .collect();
    assert_eq!(commands, ["sleep 3", "sleep 1", "sleep 2"]);
}

/// Each interleaved command reports its own failures, iterations, and output.
#[cfg(unix)]
#[test]
fn interleaved_commands_keep_their_own_state() {
    // A failure that is ignored is reported once, for its command.
    hyperfine()
        .args(["-S", "--interleave", "--runs=3", "-i", "true", "exit 1"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Ignoring non-zero exit code").count(1));

    // A failure names the iteration of the failing command.
    hyperfine()
        .args(["-S", "--interleave", "--runs=4", "true"])
        .arg("test $HYPERFINE_ITERATION -ne 2")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "terminated with non-zero exit code 1 in benchmark iteration 2.",
        ));

    // Output goes to each command's own file.
    let directory = tempfile::tempdir().unwrap();
    let output = |name: &str| directory.path().join(name);
    hyperfine()
        .args(["--interleave", "--runs=2", "--output"])
        .arg(output("a.txt"))
        .arg("--output")
        .arg(output("b.txt"))
        .args(["echo a", "echo b"])
        .assert()
        .success();
    assert_eq!(std::fs::read_to_string(output("a.txt")).unwrap(), "a\n");
    assert_eq!(std::fs::read_to_string(output("b.txt")).unwrap(), "b\n");
}
