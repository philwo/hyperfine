use std::io;
use std::mem::MaybeUninit;
use std::process::Child;

use super::coverage::{percent, Coverage};
use crate::benchmark::measurement::HardwareCounters;
use crate::metric::Metric;

/// Wait for exit without reaping: proc_pid_rusage can still inspect the zombie,
/// and the existing wait4 call can subsequently collect CPU times and peak RSS.
pub fn wait(child: &mut Child) -> io::Result<()> {
    drop(child.stdin.take());
    let mut info = MaybeUninit::uninit();
    loop {
        // SAFETY: info points to writable siginfo_t storage. WNOWAIT preserves the child.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                child.id(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Read the selected counters of an exited, unreaped child. Other counters
/// stay unset, so the results are the same as on Linux.
pub fn read(pid: u32, metrics: &[Metric]) -> HardwareCounters {
    let mut usage = MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the buffer has the layout and size requested by RUSAGE_INFO_V4.
    // Despite the pointer-to-pointer signature, this API writes directly into the buffer.
    let result = unsafe {
        libc::proc_pid_rusage(
            pid as libc::pid_t,
            libc::RUSAGE_INFO_V4,
            usage.as_mut_ptr().cast(),
        )
    };
    if result != 0 {
        return HardwareCounters::default();
    }
    // SAFETY: the call succeeded and initialized the buffer.
    let usage = unsafe { usage.assume_init() };
    select(
        metrics,
        &usage,
        usage.ri_user_time + usage.ri_system_time,
        usage.ri_child_user_time + usage.ri_child_system_time,
    )
}

/// Return the selected counters of a process that used `own_time` of CPU time
/// itself and `child_time` in the child processes it waited for (in the same
/// unit). The counters cover only the process itself, so they are reported
/// only if it used (nearly) all of that CPU time.
fn select(
    metrics: &[Metric],
    usage: &libc::rusage_info_v4,
    own_time: u64,
    child_time: u64,
) -> HardwareCounters {
    let mut counters = HardwareCounters::default();
    let coverage = Coverage::of(own_time as f64, own_time as f64 + child_time as f64);
    for &metric in metrics {
        let value = match metric {
            Metric::CpuCycles => usage.ri_cycles,
            Metric::Instructions => usage.ri_instructions,
            _ => continue,
        };
        match coverage {
            Coverage::Complete => {
                // Like macOS time(1), omit zero counters: the API can succeed on systems
                // where instruction/cycle accounting is unavailable.
                if let Some(slot) = counters.slot(metric) {
                    *slot = (value != 0).then_some(value);
                }
            }
            Coverage::Partial(fraction) => counters.unavailable.push((
                metric,
                format!(
                    "macOS counts only the command's own process; its child processes used {} \
                     of the CPU time",
                    percent(1.0 - fraction)
                ),
            )),
            Coverage::Unknown => counters.unavailable.push((
                metric,
                "the command used no measurable CPU time, so the count can't be checked for \
                 child processes"
                    .to_owned(),
            )),
        }
    }
    counters
}

/// Tests for selecting counters on macOS.
#[cfg(test)]
mod tests {
    use super::*;

    /// Counters are unavailable when waited-for child processes used CPU time.
    #[test]
    fn rejects_counts_that_miss_child_processes() {
        let metrics = [Metric::TimeWallClock, Metric::Instructions];
        // SAFETY: rusage_info_v4 consists of integers, for which zero is valid.
        let mut usage = unsafe { MaybeUninit::<libc::rusage_info_v4>::zeroed().assume_init() };
        usage.ri_instructions = 1000;
        usage.ri_cycles = 2000;

        // A process without children has complete counts, and only selected
        // counters are filled.
        let counters = select(&metrics, &usage, 500, 0);
        assert_eq!(counters.instructions, Some(1000));
        assert_eq!(counters.cpu_cycles, None);
        assert!(counters.unavailable.is_empty());

        // Children that used a measurable share of the CPU time are missing.
        let counters = select(&metrics, &usage, 100, 300);
        assert_eq!(counters.instructions, None);
        assert_eq!(
            counters.unavailable,
            [(
                Metric::Instructions,
                "macOS counts only the command's own process; its child processes used 75% \
                 of the CPU time"
                    .to_owned()
            )]
        );

        // Without CPU time, completeness is unknown.
        let counters = select(&metrics, &usage, 0, 0);
        assert_eq!(counters.instructions, None);
        assert_eq!(counters.unavailable.len(), 1);
    }
}
