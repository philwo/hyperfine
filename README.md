# hyperfine

A command-line benchmarking tool.

<img width="800" height="195" alt="hyperfine-demo-800" src="https://github.com/user-attachments/assets/9a5a45d3-df3f-4e0e-8cc9-5d8153f39e48" />


*(hyperfine in action, benchmarking [`mypy`](https://mypy-lang.org/) and [`ty`](https://ty.dev/))*


## Features

* Statistical analysis across multiple runs.
* Support for various performance metrics and hardware counters.
* Support for arbitrary shell commands.
* Constant feedback about the benchmark progress and current estimates.
* Warmup runs can be executed before the actual benchmark.
* Cache-clearing commands can be set up before each benchmark run.
* Statistical outlier detection to detect interference from other programs and caching effects.
* Export results to various formats: CSV, JSON, Markdown, AsciiDoc.
* Parameterized benchmarks (e.g. vary the number of threads).
* Cross-platform

## Usage

### Basic benchmarks

To run a benchmark, you can simply call `hyperfine <command>...`. Each argument is an executable
and its arguments. Commands run directly by default; use `-S` for shell syntax such as
pipes, redirections, and wildcards. For example:
```sh
hyperfine 'sleep 0.3'
```

Hyperfine will automatically determine the number of runs to perform for each command. By default,
it will perform *at least* 10 benchmarking runs and estimate a run count targeting roughly
3 seconds, including shell overhead and preparation and conclusion commands. To set an exact
number of runs, you can use the `-r`/`--runs` option:
```sh
hyperfine --runs 5 'sleep 0.3'
```

If you want to compare different programs, you can pass multiple commands:
```sh
hyperfine 'hexdump file' 'xxd file'
```

Commands run and appear in input order. The first command is the reference for all comparisons;
each subsequent result shows its change from that reference.

### Reading comparisons

For every metric, each benchmark after the first shows how its mean changed from the first
command's, such as `-28.2% [-28.6% … -27.9%]`. The brackets say how far that change might be off
because of run-to-run noise: with 95% confidence, the true change lies between -28.6% and
-27.9%. The interval accounts for the noise of both commands, including that of the first
command's mean, which the percentage divides by. (The `±` in the mean column is the standard
deviation of the runs.)

- **Colored** (green for decreases, red for increases): the interval excludes zero, so the
  difference is significant at the 5% level and unlikely to be noise. Only colored changes get
  a factor such as `(1.4x faster)`.
- **Plain**: the commands can't be told apart. Either they perform the same, or the difference
  is too small for the noise, and more runs (`--runs`, `--min-runs`) or a quieter system help.
- A wide interval, such as `-9.1% [-22.0% … +5.7%]`, means that the measurements are too noisy
  to say much about the size of the change.

The interval can be asymmetric, because halving is the same change as doubling, seen from the
other command: if the first command takes 100 ± 20 ms and the second 50 ± 4 ms, over 10 runs
each, the second shows `-50.0% [-56.6% … -41.5%]`, and with the order swapped,
`+100.0% [+70.8% … +130.4%]`. Both describe the same range of ratios: Fieller's interval of the
ratio of the means, which contains every ratio that Welch's t-test can't reject.

If the first command's mean is zero, or so noisy that it isn't significantly above zero, for
example the system time or cache misses of a trivial command, a percentage would be
meaningless. The change is then shown as an absolute difference in the metric's unit, such as
`+2.0 µs [-0.5 µs … +4.5 µs]`. With a single run of either command, a change has no interval
and is never significant.

The test assumes that runs are independent. By default, hyperfine runs all runs of one command
before the next, so slow drift of the system, such as thermal throttling, frequency scaling, or
background activity, can make identical commands differ significantly over thousands of runs. Be
suspicious of small but significant differences between commands that should perform the same,
and use `--interleave` for such comparisons.

### Interleaving commands

With `--interleave`, hyperfine runs the commands in rounds instead of one after the other: each
round performs one run of every command, in a new random order, so that slow changes of the
system affect all commands alike:
```sh
hyperfine --interleave --warmup 3 './baseline' './candidate'
```

All commands perform the same number of runs: the number that the slowest command needs to fill
the benchmarking time, within `--runs`, `--min-runs`, and `--max-runs`. So a fast command next to
a slow one gets fewer runs than it would get alone: a 1 ms command next to a 100 ms command gets
about 30 runs (3 s / 100 ms), only 30 ms of measurements. Use `--min-runs` to raise the count.

Warmup runs are interleaved as well, so `--warmup` warms up every command before the first
measured round. `--prepare` and `--conclude` run right before and after each run of their
command, and `--setup` and `--cleanup` can't be combined with `--interleave`. The reports follow
after the last round, in input order, so a failure or Ctrl-C leaves no partial results.

To compare Git branches, build each branch in a worktree of its own, or build binaries
beforehand, and interleave those:
```sh
hyperfine --interleave -L wt main,feature '{wt}/bin/tool'
```
Switching branches with `--prepare 'git switch ...'` instead would run before every single run
and change file modification times.

hyperfine warns about statistical outliers, runs far from the median of the primary metric, if
they shift its mean by at least 1% of the mean without them. A slow first run gets its own
warning, because it usually means that caches were cold.

### Warmup runs and preparation commands

For programs that perform a lot of disk I/O, the benchmarking results can be heavily influenced
by disk caches and whether they are cold or warm.

If you want to run the benchmark on a warm cache, you can use the `-w`/`--warmup` option to
perform a certain number of program executions before the actual benchmark:
```sh
hyperfine -S --warmup 3 'grep -R TODO *'
```

Conversely, if you want to run the benchmark for a cold cache, you can use the `-p`/`--prepare`
option to run a special command before *each* benchmark run. For example, to clear Linux filesystem caches,
you can run
```sh
sync; echo 3 | sudo tee /proc/sys/vm/drop_caches
```
To use this specific command with hyperfine, call `sudo -v` to temporarily gain sudo permissions
and then call:
```sh
hyperfine -S --prepare 'sync; echo 3 | sudo tee /proc/sys/vm/drop_caches' 'grep -R TODO *'
```

### Parameterized benchmarks

If you want to run a series of benchmarks where a single parameter is varied (say, the number of
threads), you can use the `-P`/`--parameter-scan` option and call:
```sh
hyperfine --prepare 'make clean' --parameter-scan num_threads 1 12 'make -j {num_threads}'
```
This also works with decimal numbers. The `-D`/`--parameter-step-size` option can be used
to control the step size:
```sh
hyperfine --parameter-scan delay 0.3 0.7 -D 0.2 'sleep {delay}'
```
This runs `sleep 0.3`, `sleep 0.5` and `sleep 0.7`.

For non-numeric parameters, you can also supply a list of values with the `-L`/`--parameter-list`
option:
```
hyperfine -L compiler g++,clang++ '{compiler} -O2 main.cpp'
```

A common use case is comparing the same command across multiple Git branches. Use `--setup`
to switch branches once before each set of benchmark runs, so the branch switch is not part of
the measured command:
```sh
hyperfine \
    --parameter-list branch main,performance-improvements \
    --setup 'git switch {branch}' \
    'python main.py'
```

If you need a unique value for each individual run of a benchmark command, hyperfine also exposes
the zero-based `$HYPERFINE_ITERATION` environment variable inside the benchmarked command itself:
```sh
hyperfine -S 'my-command > output-${HYPERFINE_ITERATION}.log'
```

### Intermediate shell

By default, benchmarked commands, including warmup runs, are executed directly, without an intermediate shell (`--shell=none`).
On Unix, arguments are split using shell-like quoting, so quoted arguments containing spaces are supported.
On Windows, the program receives the rest of the command line unchanged and splits it into arguments
itself, as when started from `cmd.exe`, so paths like `C:\Windows\win.ini` need no quotes and
double quotes work as usual.
Shell syntax such as pipes, redirections, environment-variable expansion, `*`, and `~` is not interpreted.
This avoids shell startup overhead and the noise from correcting for it, especially for fast commands
(< 5 ms).

Windows runs batch files (`.bat`, `.cmd`) in `cmd.exe`, so hyperfine splits their arguments like a
program would and quotes each one that contains spaces or most punctuation, as `cmd.exe` requires.
A script must keep such an argument quoted where it uses it in a command, for example as `"%~1"`,
which removes the quotes and adds them back: a bare `%~1` lets `cmd.exe` interpret characters such
as `&`.

Commands with shell syntax that would silently behave differently without a shell require an
explicit choice: use `-S` / `--shell=default` to interpret shell syntax, or `-N` / `--shell=none`
to pass it on as literal arguments. On Unix, this applies to unquoted operators such as `&&`,
`|`, `;`, `&`, or `>`, also when attached to a word (`>/dev/null`, `2>&1`), and to expansions
such as `$HOME`, `${VAR}`, `$(cmd)`, or backticks, unquoted or in double quotes. Globs (`*`, `?`,
`[...]`), a leading `~`, and braces (`{a,b}`) are passed on literally without an error, but if the
command then fails, hyperfine suggests `-S` instead of `--ignore-failure`.

On Windows, where `-S` selects `cmd.exe`, this applies to what `cmd.exe` interprets: `&`, `|`,
`<`, and `>` outside double quotes (but not `;`, and single quotes and backslashes don't quote), a
caret that escapes one of them, a parenthesis, a caret, or a quote (`^&`), line breaks, and
`%NAME%`, even in quotes, if `NAME` is set in hyperfine's environment or by `--env`, because
`cmd.exe` keeps other ones as typed. When a `cmd.exe` builtin such as `dir` can't be started,
hyperfine suggests `-S`.

A shell that the command runs explicitly interprets its own command string, so that part isn't
checked: the argument after `-c` for `sh`, `bash`, `dash`, `zsh`, `ksh`, and `fish`, and
everything after `/c` or `/k` for `cmd` and after `-Command` (`-c`) for PowerShell. The shell must
be the program that runs, possibly behind `env`, `nice`, or `taskset`, so this works without `-S`:
```sh
hyperfine 'taskset -c 0 sh -c "make >/dev/null"'
```
Words after the command string, such as positional parameters or redirections, are still
checked, because no shell interprets them. On Windows, a shell such as MSYS2's `bash` splits the
rest of the line itself, so nothing after its `-c` is checked, redirections included. For anything
else, `-N` passes the command on as is.

To enable shell syntax, use `-S` (an alias for `--shell=default`). This selects `sh`
on Unix (resolved through `PATH`) or `cmd.exe` on Windows:
```sh
hyperfine -S 'sleep 0.1 && echo done'
```

You can also select a specific shell with `--shell <SHELL>`:
```sh
hyperfine --shell zsh 'for i in {1..10000}; do echo test; done'
```

The `--setup`, `--prepare`, `--conclude`, and `--cleanup` commands always run through a shell.
They use the shell selected by `--shell`, or the platform shell (`sh` on Unix, `cmd.exe` on Windows)
when `--shell` is omitted or set to `none`.

When benchmarked commands use a shell, hyperfine *corrects for the shell spawning time*. It runs the shell with an
empty command multiple times to measure its startup time, then subtracts this time from each
time measurement.


### Shell functions

If you are using bash, you can export shell functions to directly benchmark them with hyperfine:

```bash
my_function() { sleep 1; }
export -f my_function
hyperfine --shell=bash my_function
```

Otherwise, inline the function into the benchmarked command:

```sh
hyperfine -S 'my_function() { sleep 1; }; my_function'
```

### Environment variables

Use `--env` to set environment variables for benchmark commands and their respective setup, prepare, conclude,
and cleanup commands. Assignments are space-separated and support quoting like command lines
(shell-style on Unix, like program arguments on Windows), but no shell expansion:

```sh
hyperfine --env 'OMP_NUM_THREADS=8 CFLAGS="-O3 -march=native"' 'my_command'
```

Specify once for all commands or once per benchmark command:

```sh
hyperfine \
  --env 'OMP_NUM_THREADS=8' './benchmark-cpp' \
  --env 'RAYON_NUM_THREADS=8' './benchmark-rust'
```

Use an empty `--env=` for no overrides. Values can contain parameter placeholders.
For example, the following benchmarks `my_command` with `OMP_NUM_THREADS` ranging from 1 to 8:

```sh
hyperfine -P threads 1 8 --env 'OMP_NUM_THREADS={threads}' 'my_command'
```

### Choosing metrics and units

By default, hyperfine displays wall-clock time and memory usage
(`time_wall_clock,memory_peak_resident`). Use `--metrics` with a
comma-separated list to select a different set of metrics. Each
metric can have an optional unit after it:

```sh
hyperfine \
    --metrics memory_peak_resident:MiB,time_wall_clock:ms,instructions \
    './baseline' './candidate'
```

The following metrics are available:

- **`time_wall_clock`**: Time from start to finish, including time spent waiting, in seconds.

- **`time_user`**: CPU time spent executing application and library code in user mode,
  summed across threads, in seconds.

  - Linux/macOS: Includes child-process time when parents wait for their children to finish.
  - Windows: Includes the command and its child processes.

- **`time_system`**: CPU time spent executing kernel code on the program's behalf, for example
  to read files, summed across threads, in seconds.

  - Linux/macOS: Includes child-process time when parents wait for their children to finish.
  - Windows: Includes the command and its child processes.

- **`time_cpu`**: Total CPU time, calculated as `time_user + time_system` for each run, in seconds.
  It excludes time spent sleeping or waiting without executing. CPU time is summed across
  threads, so it can exceed wall-clock time: four threads running on four cores for one second
  can consume roughly four CPU-seconds.

- **`memory_peak_resident`**: Peak memory held in physical RAM, in bytes.

  - Linux/macOS: Peak resident set size (RSS). This is the largest per-process peak among the
    command and child processes (whose usage is collected when their parents wait for them),
    *not the simultaneous total memory of the full process tree*.
  - Linux: Small peaks are unreliable for two reasons. Starting a command carries hyperfine's
    own peak (a few MiB) over into it, so a command with a smaller peak can report hyperfine's
    instead. And since Linux 6.2, the kernel keeps resident memory in counters that each CPU
    updates in batches of up to `max(32, 2 × online CPUs)` pages, and the peak that hyperfine
    receives reads them approximately, so it can also be too low, down to 0 B for small commands
    on hosts with hundreds of CPUs. hyperfine warns about peaks that are at or below its own
    peak memory, and once per session on hosts where that batch is 1 MiB or more.
  - Windows: Currently not supported.

- **`cpu_cycles`**: CPU cycles consumed.

  - Linux: Includes threads and child processes, but excludes kernel and hypervisor execution.
  - macOS: Counts only the command's own process, including its threads and kernel execution.
    Because child processes are not counted, the metric is reported as unavailable if the
    child processes that the command waited for used more than 0.1% of its CPU time. Benchmark
    the program directly instead of through a wrapper such as a shell script.
  - Windows: Currently not supported.

- **`instructions`**: Completed CPU instructions.

  - Linux/macOS: Same scope as `cpu_cycles`.
  - Windows: Currently not supported.

- **`cache_references`**: Cache accesses counted by the CPU's generic cache event.

  - Linux: Same scope as `cpu_cycles`. Cache-event definitions depend on the CPU.
  - macOS/Windows: Currently not supported.

- **`cache_misses`**: Cache misses.

  - Linux: Same scope as `cpu_cycles`. Cache-event definitions depend on the CPU.
  - macOS/Windows: Currently not supported.

- **`branch_misses`**: Mispredicted branches.

  - Linux: Same scope as `cpu_cycles`.
  - macOS/Windows: Currently not supported.

Note that hardware counters are not available when a shell is enabled (`--shell=..`).

Hardware counters are only opened when a counter metric is selected, because counting slows
down the benchmarked command: every context switch of its processes has to save and restore
the counters, and in a virtual machine, each of these updates traps to the hypervisor. Commands
that switch often, such as programs that communicate through pipes, sockets, or FUSE, can take
several times as long on bare metal, and over ten times as long in a virtual machine. Measure
the wall-clock time of such commands in a separate run without counter metrics.

On Linux, hyperfine counts on every core type of hybrid CPUs (such as Intel's P- and E-cores)
and checks that the counters ran during all of the command's CPU time. If they did not, for
example because another perf user such as `perf stat -a` or a profiler holds the counters, the
metric is reported as unavailable with the reason instead of as an incomplete count, and
`--metrics all` leaves it out.

Time measurements support units `ns`, `us`, `ms`, `s`, `min`, and `h`. Memory measurements
support `B`, `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB`, and `TiB`. Hardware counters
support `count` (1), `k` (thousand), `M` (million), and `G` (billion; `B` is accepted as well).
Hardware counters are shown with four significant digits of their mean, such as
`1.523 M ± 0.002 M`, and with as many decimals as an explicitly selected unit needs.

You can also use a preset to select a group of metrics:

| Preset | Metrics |
|:---|:---|
| `--metrics=default` | `time_wall_clock,memory_peak_resident` |
| `--metrics=time` | `time_wall_clock,time_cpu,time_user,time_system` |
| `--metrics=all` | All available metrics |

### Exporting results

Hyperfine can export results to CSV, JSON, Markdown, AsciiDoc, and org-mode. CSV exports all
selected metrics, while Markdown, AsciiDoc, and org-mode contain only the primary metric,
which is the first metric selected by `--metrics`.

#### Markdown

You can use the `--export-markdown <file>` option to create tables like the following:

| Command | Mean Wall Time [ms] | Δ (95% CI) | Factor |
|:---|---:|---:|:---|
| `find . -iregex '.*[0-9]\.c$'` | 80.0 ± 0.8 |  |  |
| `find . -iname '*[0-9].c'` | 57.4 ± 0.9 | -28.2% [-28.6% … -27.9%] |  |
| `fd -HI '.*[0-9]\.c$'` | 10.4 ± 0.7 | -87.0% [-87.2% … -86.8%] | (7.7x faster) |

Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.

The `±` in the mean column is the standard deviation of the runs, and the `Δ` column shows changes
as described in [Reading comparisons](#reading-comparisons).

#### JSON

The JSON export includes all collected metrics for each measured run (excluding warmup runs):
all time metrics, peak memory where supported, and the hardware counters selected with
`--metrics` (see [Choosing metrics and units](#choosing-metrics-and-units)).

Its `metadata` records the hyperfine version, its command-line arguments, the start time, and
the platform: operating system, architecture, kernel release, CPU model, and the host's number
of online logical CPUs, regardless of hyperfine's CPU affinity or cgroup limits.

The JSON output is useful if you want to analyze the benchmark results in more detail. The
[`scripts/`](https://github.com/sharkdp/hyperfine/tree/master/scripts) folder includes a lot
of helpful Python programs to further analyze benchmark results and create helpful
visualizations, like a histogram of runtimes or a whisker plot to compare
multiple benchmarks.

For example, these two commands create the following plots:

```bash
uvx --from 'git+https://github.com/sharkdp/hyperfine' \
  plot_histogram results.json
uvx --from 'git+https://github.com/sharkdp/hyperfine' \
  plot_whisker results.json
```

| ![](doc/histogram.png) | ![](doc/whisker.png) |
|---:|---:|


#### CSV

Use `--export-csv <file>` to export one row per command. Each metric selected by `--metrics`
contributes a group of columns, in selection order: `<metric>_unit`, `<metric>_mean`,
`<metric>_stddev`, `<metric>_median`, `<metric>_min`, and `<metric>_max`.

CSV uses explicitly selected units, or base units (seconds, bytes, or counts) when omitted.

### Detailed benchmark flowchart

The following chart explains the execution order of various benchmark runs when using options
like `--warmup`, `--prepare <cmd>`, `--setup <cmd>` or `--cleanup <cmd>`:

![](doc/execution-order.png)

## Installation

[![Packaging status](https://repology.org/badge/vertical-allrepos/hyperfine.svg?columns=3&exclude_unsupported=1)](https://repology.org/project/hyperfine/versions)

### On Ubuntu

On Ubuntu, hyperfine can be installed [from the official repositories](https://launchpad.net/ubuntu/+source/rust-hyperfine):
```
apt install hyperfine
```

Alternatively, for the latest version, you can download the appropriate `.deb` package from the [Release page](https://github.com/sharkdp/hyperfine/releases) and install it via `dpkg`:
```
wget https://github.com/sharkdp/hyperfine/releases/download/v2.0.0/hyperfine_2.0.0_amd64.deb
sudo dpkg -i hyperfine_2.0.0_amd64.deb
```

### On Fedora

On Fedora, hyperfine can be installed from the official repositories:

```sh
dnf install hyperfine
```

### On Alpine Linux

On Alpine Linux, hyperfine can be installed [from the official repositories](https://pkgs.alpinelinux.org/packages?name=hyperfine):
```
apk add hyperfine
```

### On Arch Linux

On Arch Linux, hyperfine can be installed [from the official repositories](https://archlinux.org/packages/extra/x86_64/hyperfine/):
```
pacman -S hyperfine
```

### On Debian Linux

On Debian Linux, hyperfine can be installed [from the official repositories](https://packages.debian.org/hyperfine):
```
apt install hyperfine
```

### On Exherbo Linux

On Exherbo Linux, hyperfine can be installed [from the rust repositories](https://gitlab.exherbo.org/exherbo/rust/-/tree/master/packages/sys-apps/hyperfine):
```
cave resolve -x repository/rust
cave resolve -x hyperfine
```

### On NixOS

On NixOS, hyperfine can be installed [from the official repositories](https://nixos.org/nixos/packages.html?query=hyperfine):
```
nix-env -i hyperfine
```

### On Flox

On Flox, hyperfine can be installed as follows.
```
flox install hyperfine
```
Hyperfine's version in Flox follows that of Nix.

### On openSUSE

On openSUSE, hyperfine can be installed [from the official repositories](https://software.opensuse.org/package/hyperfine):
```
zypper install hyperfine
```

### On Void Linux

Hyperfine can be installed via xbps

```
xbps-install -S hyperfine
```

### On macOS

Hyperfine can be installed via [Homebrew](https://brew.sh):
```
brew install hyperfine
```

Or you can install using [MacPorts](https://www.macports.org):
```
sudo port selfupdate
sudo port install hyperfine
```

### On FreeBSD

Hyperfine can be installed via pkg:
```
pkg install hyperfine
```

### On OpenBSD

```
doas pkg_add hyperfine
```

### On Windows

Hyperfine can be installed via [Chocolatey](https://community.chocolatey.org/packages/hyperfine), [Scoop](https://scoop.sh/#/apps?q=hyperfine&s=0&d=1&o=true&id=8f7c10f75ecf5f9e42a862c615257328e2f70f61), or [Winget](https://github.com/microsoft/winget-pkgs/tree/master/manifests/s/sharkdp/hyperfine):
```
choco install hyperfine
```
```
scoop install hyperfine
```
```
winget install hyperfine
```

### With conda

Hyperfine can be installed via [`conda`](https://conda.io/en/latest/) from the [`conda-forge`](https://anaconda.org/conda-forge/hyperfine) channel:
```
conda install -c conda-forge hyperfine
```

### With cargo (Linux, macOS, Windows)

Hyperfine can be installed from source via [cargo](https://doc.rust-lang.org/cargo/):
```
cargo install --locked hyperfine
```

Make sure that you use Rust 1.97 or newer.

### From binaries (Linux, macOS, Windows)

Download the corresponding archive from the [Release page](https://github.com/sharkdp/hyperfine/releases).

## Alternative tools

Hyperfine is inspired by [bench](https://github.com/Gabriella439/bench).

## Integration with other tools

[Chronologer](https://github.com/dandavison/chronologer) is a tool that uses `hyperfine` to
visualize changes in benchmark timings across your Git history.

[Bencher](https://github.com/bencherdev/bencher) is a continuous benchmarking tool that supports `hyperfine` to
track benchmarks and catch performance regressions in CI.

Drop hyperfine JSON outputs onto the [Venz](https://try.venz.dev) chart to visualize the results,
and manage hyperfine configurations.

Make sure to check out the [`scripts` folder](https://github.com/sharkdp/hyperfine/tree/master/scripts)
in this repository for a set of tools to work with `hyperfine` benchmark results.

## Origin of the name

The name *hyperfine* was chosen in reference to the hyperfine levels of caesium 133 which play a crucial role in the
[definition of our base unit of time](https://en.wikipedia.org/wiki/Second#History_of_definition)
— the second.

## Citing hyperfine

Thank you for considering citing hyperfine in your research work. Please see the information
in the sidebar on how to properly cite hyperfine.

## License

`hyperfine` is dual-licensed under the terms of the MIT License and the Apache License 2.0.

See the [LICENSE-APACHE](LICENSE-APACHE) and [LICENSE-MIT](LICENSE-MIT) files for details.
