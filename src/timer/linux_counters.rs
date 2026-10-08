use std::fs::File;
use std::io::Read;

use crate::benchmark::measurement::HardwareCounters;
use crate::metric::Metric;

/// Disabled events on the spawning thread, inherited and enabled by the child's exec.
/// The parent never enables its own events, so its work is not counted.
pub struct CounterGroup {
    events: Vec<(Metric, File)>,
}

impl CounterGroup {
    /// Open the selected counter metrics; metrics whose events fail to open
    /// are left out and read as unavailable.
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
        open::open_events(metrics, &mut open::perf_event_open)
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
    pub fn new(_metrics: &[Metric]) -> Self {
        Self { events: Vec::new() }
    }

    /// Read raw counts after the child has exited. Like poop, do not scale for multiplexing.
    pub fn read(mut self) -> HardwareCounters {
        let mut counters = HardwareCounters::default();
        for (metric, event) in &mut self.events {
            let mut bytes = [0; 8];
            if event.read_exact(&mut bytes).is_ok() {
                if let Some(slot) = counters.slot(*metric) {
                    *slot = Some(u64::from_ne_bytes(bytes));
                }
            }
        }
        counters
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
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

    use perf_event_open_sys::bindings::{self, perf_event_attr};

    use super::CounterGroup;
    use crate::metric::Metric;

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
    /// program and everything it starts.
    fn counter_attr(type_: u32, config: u64) -> perf_event_attr {
        let mut attr = perf_event_attr {
            type_,
            size: std::mem::size_of::<perf_event_attr>() as u32,
            config,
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

    /// Open one group with the selected counter metrics through `open`, which
    /// behaves like [`perf_event_open`]. Other metrics are ignored.
    pub fn open_events(
        metrics: &[Metric],
        open: &mut dyn FnMut(&perf_event_attr, RawFd) -> io::Result<OwnedFd>,
    ) -> CounterGroup {
        let mut leader = -1;
        let mut events = Vec::new();
        for &metric in metrics {
            let Some(config) = hardware_event(metric) else {
                continue;
            };
            let attr = counter_attr(bindings::PERF_TYPE_HARDWARE, config);
            let Ok(fd) = open(&attr, leader) else {
                continue;
            };
            if leader == -1 {
                leader = fd.as_raw_fd();
            }
            events.push((metric, File::from(fd)));
        }
        CounterGroup { events }
    }

    /// Tests for opening events through a fake opener.
    #[cfg(test)]
    mod tests {
        use super::*;

        /// An opener that records each request and hands out descriptors for
        /// /dev/null, failing for events in `failing`.
        struct FakeOpener {
            requests: Vec<(u32, u64, RawFd, perf_event_attr)>,
            failing: Vec<(u32, u64)>,
        }

        impl FakeOpener {
            fn new() -> Self {
                Self {
                    requests: Vec::new(),
                    failing: Vec::new(),
                }
            }

            fn open(&mut self, attr: &perf_event_attr, group_fd: RawFd) -> io::Result<OwnedFd> {
                self.requests
                    .push((attr.type_, attr.config, group_fd, *attr));
                if self.failing.contains(&(attr.type_, attr.config)) {
                    return Err(io::Error::from_raw_os_error(libc::ENOENT));
                }
                Ok(File::open("/dev/null")?.into())
            }
        }

        /// Open `metrics` through a fake opener and return the group and the
        /// requests it made.
        fn open_with_fake(
            metrics: &[Metric],
            fake: &mut FakeOpener,
        ) -> (CounterGroup, Vec<(u32, u64, RawFd)>) {
            let group = open_events(metrics, &mut |attr, group_fd| fake.open(attr, group_fd));
            let requests = fake
                .requests
                .iter()
                .map(|&(type_, config, group_fd, _)| (type_, config, group_fd))
                .collect();
            (group, requests)
        }

        /// Without counter metrics, no event is opened.
        #[test]
        fn opens_nothing_without_counter_metrics() {
            for metrics in [
                &[][..],
                &[Metric::TimeWallClock, Metric::MemoryPeakResident][..],
            ] {
                let mut fake = FakeOpener::new();
                let (group, requests) = open_with_fake(metrics, &mut fake);
                assert!(requests.is_empty(), "{:?}: {:?}", metrics, requests);
                assert!(group.events.is_empty());
            }
        }

        /// Exactly the selected counter metrics are opened, in one group.
        #[test]
        fn opens_exactly_the_selected_events() {
            let mut fake = FakeOpener::new();
            let (group, requests) = open_with_fake(
                &[
                    Metric::TimeWallClock,
                    Metric::Instructions,
                    Metric::BranchMisses,
                ],
                &mut fake,
            );
            let leader = group.events[0].1.as_raw_fd();
            assert_eq!(
                requests,
                [
                    (
                        bindings::PERF_TYPE_HARDWARE,
                        bindings::PERF_COUNT_HW_INSTRUCTIONS.into(),
                        -1
                    ),
                    (
                        bindings::PERF_TYPE_HARDWARE,
                        bindings::PERF_COUNT_HW_BRANCH_MISSES.into(),
                        leader
                    ),
                ]
            );
            assert_eq!(
                group
                    .events
                    .iter()
                    .map(|(metric, _)| *metric)
                    .collect::<Vec<_>>(),
                [Metric::Instructions, Metric::BranchMisses]
            );

            // Every event counts only the exec'd command's user-space work.
            for (_, _, _, attr) in &fake.requests {
                assert_eq!(attr.disabled(), 1);
                assert_eq!(attr.enable_on_exec(), 1);
                assert_eq!(attr.inherit(), 1);
                assert_eq!(attr.exclude_kernel(), 1);
                assert_eq!(attr.exclude_hv(), 1);
            }
        }

        /// Events that fail to open are left out, and the next one leads the group.
        #[test]
        fn leaves_out_events_that_fail_to_open() {
            let mut fake = FakeOpener::new();
            fake.failing.push((
                bindings::PERF_TYPE_HARDWARE,
                bindings::PERF_COUNT_HW_CPU_CYCLES.into(),
            ));
            let (group, requests) =
                open_with_fake(&[Metric::CpuCycles, Metric::Instructions], &mut fake);

            // The first event that opens leads the group.
            assert_eq!(requests[1].2, -1);
            assert_eq!(
                group
                    .events
                    .iter()
                    .map(|(metric, _)| *metric)
                    .collect::<Vec<_>>(),
                [Metric::Instructions]
            );
        }
    }
}
