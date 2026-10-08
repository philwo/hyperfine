//! Hardware counters on Linux, counted by inherited perf events on every core
//! PMU and checked against the command's CPU time.

use std::fs::File;
use std::io::{self, Read};

use super::coverage::{percent, Coverage};
use crate::benchmark::measurement::HardwareCounters;
use crate::metric::Metric;

/// An event's count with the times it was enabled and running, in nanoseconds,
/// summed over the inheriting tasks.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reading {
    value: u64,
    enabled: u64,
    running: u64,
}

/// Why a counter metric has no value.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Problem {
    /// No PMU opened the metric's event.
    NotOpened,
    /// An event could not be read.
    ReadFailed,
    /// The command's CPU time is unknown, so completeness can't be checked.
    CoverageUnknown,
    /// The events counted only this fraction of the command's CPU time.
    Partial(f64),
}

/// An opened event that counts a metric on one PMU.
struct Event {
    metric: Metric,
    file: File,
}

/// Disabled events on the spawning thread, inherited and enabled by the child's exec.
/// The parent never enables its own events, so its work is not counted.
pub struct CounterGroup {
    /// The selected counter metrics, including those that failed to open.
    metrics: Vec<Metric>,
    /// One event per selected metric and PMU that opened it.
    events: Vec<Event>,
    /// A software task-clock event, whose enabled time is the counted tasks'
    /// CPU time.
    reference: Option<File>,
    /// The number of core types of this CPU. A metric with fewer events misses
    /// the time spent on some of them.
    core_types: usize,
    /// The first error per metric, reported if its event opened nowhere.
    open_errors: Vec<(Metric, io::Error)>,
}

impl CounterGroup {
    /// Open the selected counter metrics on every core PMU; metrics whose
    /// events fail to open read as unavailable.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            target_arch = "aarch64",
            target_arch = "x86_64",
            target_arch = "riscv64",
            target_arch = "powerpc64",
            target_arch = "loongarch64"
        )
    ))]
    pub fn new(metrics: &[Metric]) -> Self {
        let pmus = open::core_pmus(std::path::Path::new(open::PMU_DEVICES));
        Self::open(metrics, &pmus, &mut open::perf_event_open)
    }

    #[cfg(not(all(
        target_pointer_width = "64",
        any(
            target_arch = "aarch64",
            target_arch = "x86_64",
            target_arch = "riscv64",
            target_arch = "powerpc64",
            target_arch = "loongarch64"
        )
    )))]
    pub fn new(metrics: &[Metric]) -> Self {
        Self {
            metrics: metrics.to_vec(),
            events: Vec::new(),
            reference: None,
            core_types: 1,
            open_errors: Vec::new(),
        }
    }

    /// Read the counts after the child has exited. A metric's count is the sum
    /// over the PMUs that counted it, reported only if they counted all of the
    /// command's CPU time, so it never needs scaling for multiplexing.
    pub fn read(self) -> HardwareCounters {
        // Read the reference first: the command's CPU time.
        let reference = self.reference.as_ref().and_then(read_event);

        // Check each metric's readings against it.
        let mut counters = HardwareCounters::default();
        for &metric in &self.metrics {
            let readings: Vec<_> = self
                .events
                .iter()
                .filter(|event| event.metric == metric)
                .map(|event| read_event(&event.file))
                .collect();
            let missing_core_types = readings.len() < self.core_types;
            match counted_value(&readings, reference) {
                Ok(value) => {
                    if let Some(slot) = counters.slot(metric) {
                        *slot = Some(value);
                    }
                }
                Err(problem) => {
                    let open_error = self
                        .open_errors
                        .iter()
                        .find(|(failed, _)| *failed == metric)
                        .map(|(_, error)| error);
                    counters
                        .unavailable
                        .push((metric, describe(problem, open_error, missing_core_types)));
                }
            }
        }
        counters
    }
}

/// Read an event opened with `PERF_FORMAT_TOTAL_TIME_ENABLED` and
/// `PERF_FORMAT_TOTAL_TIME_RUNNING`.
fn read_event(mut file: &File) -> Option<Reading> {
    let mut bytes = [0; 24];
    file.read_exact(&mut bytes).ok()?;
    let word = |index: usize| {
        let mut word = [0; 8];
        word.copy_from_slice(&bytes[8 * index..8 * (index + 1)]);
        u64::from_ne_bytes(word)
    };
    Some(Reading {
        value: word(0),
        enabled: word(1),
        running: word(2),
    })
}

/// Sum a metric's readings on the PMUs that have its event, if together they
/// counted the CPU time that the reference measured.
fn counted_value(readings: &[Option<Reading>], reference: Option<Reading>) -> Result<u64, Problem> {
    if readings.is_empty() {
        return Err(Problem::NotOpened);
    }
    let readings: Vec<Reading> = readings
        .iter()
        .copied()
        .collect::<Option<_>>()
        .ok_or(Problem::ReadFailed)?;
    let reference = reference.ok_or(Problem::CoverageUnknown)?;
    let running: u64 = readings.iter().map(|reading| reading.running).sum();
    match Coverage::of(running as f64, reference.enabled as f64) {
        Coverage::Complete => Ok(readings.iter().map(|reading| reading.value).sum()),
        Coverage::Partial(fraction) => Err(Problem::Partial(fraction)),
        Coverage::Unknown => Err(Problem::CoverageUnknown),
    }
}

/// Explain why a metric is unavailable, completing "Metric 'x' is unavailable
/// for 'command': ...".
fn describe(problem: Problem, open_error: Option<&io::Error>, missing_core_types: bool) -> String {
    match problem {
        Problem::NotOpened => format!(
            "perf_event_open failed{}; check that the CPU (or virtual machine) provides \
             hardware counters and that kernel.perf_event_paranoid allows them",
            open_error.map_or_else(String::new, |error| format!(" with '{error}'"))
        ),
        Problem::ReadFailed => "its counter could not be read".to_owned(),
        Problem::CoverageUnknown => {
            "the command's CPU time could not be measured to check that the count is complete"
                .to_owned()
        }
        Problem::Partial(fraction) if missing_core_types => format!(
            "it was counted during only {} of the command's CPU time, and this CPU has core \
             types that can't count it",
            percent(fraction)
        ),
        Problem::Partial(fraction) => format!(
            "it was counted during only {} of the command's CPU time; another perf user \
             (perf stat -a, perf record, a profiler) may hold the PMU",
            percent(fraction)
        ),
    }
}

/// Opening events through `perf_event_open`, whose bindings exist only for
/// these targets.
#[cfg(all(
    target_pointer_width = "64",
    any(
        target_arch = "aarch64",
        target_arch = "x86_64",
        target_arch = "riscv64",
        target_arch = "powerpc64",
        target_arch = "loongarch64"
    )
))]
mod open {
    use std::fs::{self, File};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::path::Path;

    use perf_event_open_sys::bindings::{self, perf_event_attr};

    use super::{CounterGroup, Event};
    use crate::metric::Metric;

    /// The directory in which the kernel lists PMUs.
    pub const PMU_DEVICES: &str = "/sys/bus/event_source/devices";

    /// Opens one event for the calling thread, in the group led by `group_fd`
    /// (-1 starts a new group), like [`perf_event_open`].
    pub type Opener<'a> = dyn FnMut(&perf_event_attr, RawFd) -> io::Result<OwnedFd> + 'a;

    /// Open one event for the calling thread, in the group led by `group_fd`
    /// (-1 starts a new group).
    pub fn perf_event_open(attr: &perf_event_attr, group_fd: RawFd) -> io::Result<OwnedFd> {
        // Attach counters to the calling thread.
        const CURRENT_THREAD: libc::pid_t = 0;
        // Count on whichever CPU the task runs on.
        const ANY_CPU: libc::c_int = -1;

        // The kernel may write the supported size back into the attributes.
        let mut attr = *attr;
        // SAFETY: attr is initialized and sized for the kernel API.
        let fd = unsafe {
            perf_event_open_sys::perf_event_open(
                &mut attr,
                CURRENT_THREAD,
                ANY_CPU,
                group_fd,
                bindings::PERF_FLAG_FD_CLOEXEC.into(),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: perf_event_open returned a new, valid descriptor.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Return the types of the CPU's core PMUs: the PMUs under `root` with a `cpus`
    /// file, which hybrid CPUs have one of per core type (Intel's `cpu_core` and
    /// `cpu_atom`, Arm's big.LITTLE PMUs). perf uses the same rule. Empty for a CPU
    /// with a single core PMU without that file (`cpu`), which the legacy hardware
    /// event type reaches.
    pub fn core_pmus(root: &Path) -> Vec<u32> {
        let Ok(entries) = fs::read_dir(root) else {
            return Vec::new();
        };
        let mut pmus: Vec<_> = entries
            .flatten()
            .filter(|entry| entry.path().join("cpus").exists())
            .filter_map(|entry| {
                let type_ = fs::read_to_string(entry.path().join("type")).ok()?;
                Some((entry.file_name(), type_.trim().parse::<u32>().ok()?))
            })
            .collect();
        pmus.sort();
        pmus.into_iter().map(|(_, type_)| type_).collect()
    }

    /// Return the generic hardware event that counts a metric, if any.
    fn hardware_event(metric: Metric) -> Option<u64> {
        let event = match metric {
            Metric::CpuCycles => bindings::PERF_COUNT_HW_CPU_CYCLES,
            Metric::Instructions => bindings::PERF_COUNT_HW_INSTRUCTIONS,
            Metric::CacheReferences => bindings::PERF_COUNT_HW_CACHE_REFERENCES,
            Metric::CacheMisses => bindings::PERF_COUNT_HW_CACHE_MISSES,
            Metric::BranchMisses => bindings::PERF_COUNT_HW_BRANCH_MISSES,
            _ => return None,
        };
        Some(event.into())
    }

    /// Describe an event that counts the user-space work of the next exec'd
    /// program and everything it starts, readable with its enabled and running
    /// times.
    fn event_attr(type_: u32, config: u64) -> perf_event_attr {
        let mut attr = perf_event_attr {
            type_,
            size: std::mem::size_of::<perf_event_attr>() as u32,
            config,
            read_format: u64::from(
                bindings::PERF_FORMAT_TOTAL_TIME_ENABLED | bindings::PERF_FORMAT_TOTAL_TIME_RUNNING,
            ),
            ..Default::default()
        };
        // Don't start counting immediately.
        attr.set_disabled(1);
        // Start counting when the child executes the benchmark program.
        attr.set_enable_on_exec(1);
        // New child processes and threads inherit the counters.
        attr.set_inherit(1);
        // Exclude kernel execution.
        attr.set_exclude_kernel(1);
        // Exclude hypervisor execution.
        attr.set_exclude_hv(1);
        attr
    }

    impl CounterGroup {
        /// Open the selected counter metrics through `open`, with one group per
        /// core PMU in `core_pmus`, or one legacy group if that is empty, plus a
        /// task-clock reference. Other metrics are ignored.
        pub fn open(metrics: &[Metric], core_pmus: &[u32], open: &mut Opener<'_>) -> Self {
            // Select the hardware events that count the selected metrics.
            let selected: Vec<_> = metrics
                .iter()
                .filter_map(|&metric| Some((metric, hardware_event(metric)?)))
                .collect();
            let mut group = Self {
                metrics: selected.iter().map(|&(metric, _)| metric).collect(),
                events: Vec::new(),
                reference: None,
                core_types: core_pmus.len().max(1),
                open_errors: Vec::new(),
            };
            if selected.is_empty() {
                return group;
            }

            // Count on each core PMU through its extended type. A PMU that
            // opens none of the events means that the kernel or the PMU driver
            // lacks extended types. Then count with the legacy type alone, so
            // that no work is counted twice.
            let extended = !core_pmus.is_empty()
                && core_pmus
                    .iter()
                    .all(|&pmu| group.open_pmu(&selected, Some(pmu), open) > 0);
            if !extended {
                group.events.clear();
                group.open_errors.clear();
                group.open_pmu(&selected, None, open);
            }

            // Measure the CPU time that complete counts must cover.
            if !group.events.is_empty() {
                let attr = event_attr(
                    bindings::PERF_TYPE_SOFTWARE,
                    bindings::PERF_COUNT_SW_TASK_CLOCK.into(),
                );
                group.reference = open(&attr, -1).ok().map(File::from);
            }
            group
        }

        /// Open a group of the selected events on a core PMU, or with the
        /// legacy type for `None`, and return how many opened. The first event
        /// that opens leads the group.
        fn open_pmu(
            &mut self,
            selected: &[(Metric, u64)],
            pmu: Option<u32>,
            open: &mut Opener<'_>,
        ) -> usize {
            let mut leader = -1;
            let mut opened = 0;
            for &(metric, event) in selected {
                let config = match pmu {
                    Some(pmu) => event | u64::from(pmu) << bindings::PERF_PMU_TYPE_SHIFT,
                    None => event,
                };
                match open(&event_attr(bindings::PERF_TYPE_HARDWARE, config), leader) {
                    Ok(fd) => {
                        if leader == -1 {
                            leader = fd.as_raw_fd();
                        }
                        self.events.push(Event {
                            metric,
                            file: File::from(fd),
                        });
                        opened += 1;
                    }
                    Err(error) => {
                        if !self.open_errors.iter().any(|(failed, _)| *failed == metric) {
                            self.open_errors.push((metric, error));
                        }
                    }
                }
            }
            opened
        }
    }

    /// Tests for opening events through a fake opener.
    #[cfg(test)]
    mod tests {
        use std::io::{Seek, Write};

        use super::*;

        /// The generic hardware event type.
        const HARDWARE: u32 = bindings::PERF_TYPE_HARDWARE;
        /// The software event type.
        const SOFTWARE: u32 = bindings::PERF_TYPE_SOFTWARE;
        /// The task-clock reference event.
        const TASK_CLOCK: u64 = bindings::PERF_COUNT_SW_TASK_CLOCK as u64;
        /// The instructions event.
        const INSTRUCTIONS: u64 = bindings::PERF_COUNT_HW_INSTRUCTIONS as u64;
        /// The CPU cycles event.
        const CPU_CYCLES: u64 = bindings::PERF_COUNT_HW_CPU_CYCLES as u64;
        /// The branch misses event.
        const BRANCH_MISSES: u64 = bindings::PERF_COUNT_HW_BRANCH_MISSES as u64;

        /// The PMU types of Intel's hybrid `cpu_core` and `cpu_atom` PMUs.
        const HYBRID: [u32; 2] = [4, 10];

        /// Return an event's config on a core PMU with the given type.
        fn on(pmu: u32, event: u64) -> u64 {
            event | u64::from(pmu) << 32
        }

        /// An opener that records each request, fails for the events in
        /// `failing`, and otherwise hands out files that read as `readings`
        /// specifies, or as empty.
        #[derive(Default)]
        struct FakeOpener {
            requests: Vec<(u32, u64, RawFd)>,
            attrs: Vec<perf_event_attr>,
            failing: Vec<(u32, u64)>,
            readings: Vec<((u32, u64), [u64; 3])>,
        }

        impl FakeOpener {
            fn open(&mut self, attr: &perf_event_attr, group_fd: RawFd) -> io::Result<OwnedFd> {
                let event = (attr.type_, attr.config);
                self.requests.push((attr.type_, attr.config, group_fd));
                self.attrs.push(*attr);
                if self.failing.contains(&event) {
                    return Err(io::Error::from_raw_os_error(libc::ENOENT));
                }
                let mut file = tempfile::tempfile()?;
                if let Some((_, words)) = self.readings.iter().find(|(e, _)| *e == event) {
                    for word in words {
                        file.write_all(&word.to_ne_bytes())?;
                    }
                    file.rewind()?;
                }
                Ok(file.into())
            }

            /// Open `metrics` on `pmus` through this opener.
            fn open_group(&mut self, metrics: &[Metric], pmus: &[u32]) -> CounterGroup {
                CounterGroup::open(metrics, pmus, &mut |attr, group_fd| {
                    self.open(attr, group_fd)
                })
            }
        }

        /// Return the metrics of a group's events, in order.
        fn event_metrics(group: &CounterGroup) -> Vec<Metric> {
            group.events.iter().map(|event| event.metric).collect()
        }

        /// Core PMUs are the sysfs PMUs with a cpus file, ordered by name.
        #[test]
        fn finds_core_pmus_by_their_cpus_file() {
            // Create PMU directories with the given type, and optionally a cpus file.
            let fixture = |pmus: &[(&str, u32, Option<&str>)]| {
                let root = tempfile::tempdir().unwrap();
                for &(name, type_, cpus) in pmus {
                    let pmu = root.path().join(name);
                    fs::create_dir(&pmu).unwrap();
                    fs::write(pmu.join("type"), format!("{type_}\n")).unwrap();
                    if let Some(cpus) = cpus {
                        fs::write(pmu.join("cpus"), cpus).unwrap();
                    }
                }
                root
            };

            // A hybrid Intel CPU, with uncore PMUs that list a cpumask instead.
            let root = fixture(&[
                ("cpu_core", 4, Some("0-15\n")),
                ("cpu_atom", 10, Some("16-31\n")),
                ("uncore_imc_0", 22, None),
                ("software", 1, None),
            ]);
            fs::write(root.path().join("uncore_imc_0/cpumask"), "0\n").unwrap();
            assert_eq!(core_pmus(root.path()), [10, 4]);

            // A CPU with a single core PMU, reached through the legacy type.
            let root = fixture(&[("cpu", 4, None), ("software", 1, None)]);
            assert!(core_pmus(root.path()).is_empty());

            // An unreadable directory has no core PMUs either.
            assert!(core_pmus(&root.path().join("missing")).is_empty());
        }

        /// Without counter metrics, no event is opened, not even the reference.
        #[test]
        fn opens_nothing_without_counter_metrics() {
            for metrics in [
                &[][..],
                &[Metric::TimeWallClock, Metric::MemoryPeakResident][..],
            ] {
                for pmus in [&[][..], &HYBRID[..]] {
                    let mut fake = FakeOpener::default();
                    let group = fake.open_group(metrics, pmus);
                    assert!(fake.requests.is_empty(), "{:?}", fake.requests);
                    assert!(group.events.is_empty());
                    assert!(group.reference.is_none());
                }
            }
        }

        /// Each selected metric opens one event per core PMU, plus one task-clock reference.
        #[test]
        fn opens_exactly_the_selected_events_per_core_pmu() {
            // Without core PMUs, a legacy group counts on every CPU.
            let mut fake = FakeOpener::default();
            fake.open_group(&[Metric::TimeWallClock, Metric::Instructions], &[]);
            assert_eq!(
                fake.requests,
                [(HARDWARE, INSTRUCTIONS, -1), (SOFTWARE, TASK_CLOCK, -1)]
            );

            // A hybrid CPU gets one group per core type.
            let mut fake = FakeOpener::default();
            fake.open_group(&[Metric::Instructions], &HYBRID);
            assert_eq!(
                fake.requests,
                [
                    (HARDWARE, on(4, INSTRUCTIONS), -1),
                    (HARDWARE, on(10, INSTRUCTIONS), -1),
                    (SOFTWARE, TASK_CLOCK, -1)
                ]
            );

            // Every event counts only the exec'd command's user-space work, and
            // reads with its enabled and running times.
            for attr in &fake.attrs {
                assert_eq!(attr.disabled(), 1);
                assert_eq!(attr.enable_on_exec(), 1);
                assert_eq!(attr.inherit(), 1);
                assert_eq!(attr.exclude_kernel(), 1);
                assert_eq!(attr.exclude_hv(), 1);
                assert_eq!(attr.read_format, 3);
            }
        }

        /// Each PMU gets its own group, led by its first event.
        #[test]
        fn groups_events_per_pmu() {
            let mut fake = FakeOpener::default();
            let group = fake.open_group(&[Metric::Instructions, Metric::BranchMisses], &HYBRID);
            let leader = |index: usize| group.events[index].file.as_raw_fd();
            assert_eq!(
                fake.requests,
                [
                    (HARDWARE, on(4, INSTRUCTIONS), -1),
                    (HARDWARE, on(4, BRANCH_MISSES), leader(0)),
                    (HARDWARE, on(10, INSTRUCTIONS), -1),
                    (HARDWARE, on(10, BRANCH_MISSES), leader(2)),
                    (SOFTWARE, TASK_CLOCK, -1)
                ]
            );
        }

        /// An event that fails on one PMU is left out there but still counted on the others.
        #[test]
        fn leaves_out_events_missing_on_one_pmu() {
            let mut fake = FakeOpener::default();
            fake.failing.push((HARDWARE, on(10, CPU_CYCLES)));
            let group = fake.open_group(&[Metric::CpuCycles, Metric::Instructions], &HYBRID);

            // The first event that opens on a PMU leads its group.
            assert_eq!(fake.requests[3], (HARDWARE, on(10, INSTRUCTIONS), -1));
            assert_eq!(
                event_metrics(&group),
                [
                    Metric::CpuCycles,
                    Metric::Instructions,
                    Metric::Instructions
                ]
            );
            assert!(group.reference.is_some());
        }

        /// A PMU without extended types closes the per-PMU groups in favor of one legacy group.
        #[test]
        fn falls_back_to_the_legacy_group_without_extended_types() {
            let mut fake = FakeOpener::default();
            fake.failing.push((HARDWARE, on(10, CPU_CYCLES)));
            fake.failing.push((HARDWARE, on(10, INSTRUCTIONS)));
            let group = fake.open_group(&[Metric::CpuCycles, Metric::Instructions], &HYBRID);

            // Only the legacy group stays open, so nothing is counted twice.
            assert_eq!(
                fake.requests[4..],
                [
                    (HARDWARE, CPU_CYCLES, -1),
                    (HARDWARE, INSTRUCTIONS, group.events[0].file.as_raw_fd()),
                    (SOFTWARE, TASK_CLOCK, -1)
                ]
            );
            assert_eq!(
                event_metrics(&group),
                [Metric::CpuCycles, Metric::Instructions]
            );
            assert!(group.open_errors.is_empty());
        }

        /// A metric that opens on no PMU is unavailable with the open error.
        #[test]
        fn reports_events_that_open_nowhere() {
            let mut fake = FakeOpener::default();
            fake.failing.push((HARDWARE, INSTRUCTIONS));
            let counters = fake.open_group(&[Metric::Instructions], &[]).read();

            // Without events, there is nothing to compare with a reference.
            assert_eq!(fake.requests, [(HARDWARE, INSTRUCTIONS, -1)]);
            assert_eq!(counters.instructions, None);
            assert_eq!(counters.unavailable.len(), 1);
            let (metric, reason) = &counters.unavailable[0];
            assert_eq!(*metric, Metric::Instructions);
            assert!(reason.starts_with("perf_event_open failed with 'No such file or directory"));
        }

        /// Counts are unavailable if the task-clock reference fails to open.
        #[test]
        fn rejects_counts_without_a_reference() {
            let mut fake = FakeOpener::default();
            fake.failing.push((SOFTWARE, TASK_CLOCK));
            fake.readings
                .push(((HARDWARE, INSTRUCTIONS), [1000, 50, 50]));
            let group = fake.open_group(&[Metric::Instructions], &[]);
            assert!(group.reference.is_none());
            assert_eq!(event_metrics(&group), [Metric::Instructions]);

            let counters = group.read();
            assert_eq!(counters.instructions, None);
            assert!(counters.unavailable[0]
                .1
                .contains("CPU time could not be measured"));
        }

        /// Counts of all core PMUs add up when together they cover the CPU time.
        #[test]
        fn sums_counts_over_core_pmus() {
            let mut fake = FakeOpener::default();
            fake.readings.extend([
                ((HARDWARE, on(4, INSTRUCTIONS)), [100, 80, 30]),
                ((HARDWARE, on(10, INSTRUCTIONS)), [50, 70, 20]),
                ((SOFTWARE, TASK_CLOCK), [50, 50, 50]),
            ]);
            let counters = fake.open_group(&[Metric::Instructions], &HYBRID).read();
            assert_eq!(counters.instructions, Some(150));
            assert!(counters.unavailable.is_empty());
        }
    }
}

/// Tests for reading counts and checking their coverage.
#[cfg(test)]
mod tests {
    use super::*;

    /// Return a reading of `value` that ran for `running` of `enabled` ns.
    fn reading(value: u64, enabled: u64, running: u64) -> Option<Reading> {
        Some(Reading {
            value,
            enabled,
            running,
        })
    }

    /// Counts are reported only with complete, known coverage.
    #[test]
    fn counts_need_complete_coverage() {
        let reference = reading(0, 1000, 1000);

        // Readings of all core types add up.
        assert_eq!(
            counted_value(&[reading(7, 900, 600), reading(5, 800, 400)], reference),
            Ok(12)
        );
        // A genuine zero count is a value.
        assert_eq!(counted_value(&[reading(0, 1000, 1000)], reference), Ok(0));

        // A partly scheduled event or a missing core type is incomplete.
        assert_eq!(
            counted_value(&[reading(7, 1000, 600)], reference),
            Err(Problem::Partial(0.6))
        );
        assert_eq!(
            counted_value(&[reading(0, 1000, 0)], reference),
            Err(Problem::Partial(0.0))
        );

        // Without a usable reference, completeness is unknown.
        assert_eq!(
            counted_value(&[reading(7, 1000, 1000)], None),
            Err(Problem::CoverageUnknown)
        );
        assert_eq!(
            counted_value(&[reading(0, 0, 0)], reading(0, 0, 0)),
            Err(Problem::CoverageUnknown)
        );

        // Missing events and failed reads make the metric unavailable.
        assert_eq!(counted_value(&[], reference), Err(Problem::NotOpened));
        assert_eq!(
            counted_value(&[reading(7, 1000, 1000), None], reference),
            Err(Problem::ReadFailed)
        );
    }

    /// Incomplete counts name the likely cause.
    #[test]
    fn explains_incomplete_counts() {
        assert_eq!(
            describe(Problem::Partial(0.0), None, false),
            "it was counted during only 0% of the command's CPU time; another perf user \
             (perf stat -a, perf record, a profiler) may hold the PMU"
        );
        assert_eq!(
            describe(Problem::Partial(0.456), None, true),
            "it was counted during only 45.6% of the command's CPU time, and this CPU has \
             core types that can't count it"
        );
    }
}
