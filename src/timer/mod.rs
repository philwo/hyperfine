mod wall_clock_timer;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod coverage;
#[cfg(target_os = "linux")]
mod linux_counters;
#[cfg(target_os = "macos")]
mod macos_counters;

#[cfg(windows)]
mod windows_timer;

#[cfg(not(windows))]
mod unix_timer;

#[cfg(target_os = "linux")]
use nix::fcntl::{splice, SpliceFFlags};
#[cfg(target_os = "linux")]
use std::fs::File;
#[cfg(target_os = "linux")]
use std::os::fd::AsFd;

#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;

use crate::benchmark::measurement::Measurement;
use crate::metric::Metric;
use wall_clock_timer::WallClockTimer;

use std::io::Read;
use std::process::{ChildStdout, Command};

use anyhow::Result;

/// Discard the output of a child process.
fn discard(output: ChildStdout) {
    const CHUNK_SIZE: usize = 64 << 10;

    #[cfg(target_os = "linux")]
    {
        if let Ok(file) = File::create("/dev/null") {
            while let Ok(bytes) = splice(
                output.as_fd(),
                None,
                file.as_fd(),
                None,
                CHUNK_SIZE,
                SpliceFFlags::empty(),
            ) {
                if bytes == 0 {
                    break;
                }
            }
        }
    }

    let mut output = output;
    let mut buf = [0; CHUNK_SIZE];
    while let Ok(bytes) = output.read(&mut buf) {
        if bytes == 0 {
            break;
        }
    }
}

/// What a run collects besides its wall-clock time, CPU times, peak memory and
/// exit status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Collection {
    /// Hardware counter metrics to count, without duplicates. Counting costs
    /// time on every context switch of the command, so nothing is opened when
    /// this is empty.
    pub counters: Vec<Metric>,
    /// Whether to compare the command's peak memory with hyperfine's own, to
    /// flag peaks that Linux can't measure reliably.
    pub check_memory: bool,
}

/// Execute the given command and return a timing summary
pub fn execute_and_measure(mut command: Command, _collection: &Collection) -> Result<Measurement> {
    // Open counters before spawning: the child inherits them and enables them at exec.
    #[cfg(target_os = "linux")]
    let counters = (!_collection.counters.is_empty())
        .then(|| linux_counters::CounterGroup::new(&_collection.counters));
    #[cfg(not(windows))]
    let cpu_timer = self::unix_timer::CPUTimer::start();

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        // Create the process in a suspended state so that we don't miss any cpu time between process creation and `CPUTimer` start.
        command.creation_flags(CREATE_SUSPENDED);
    }

    let wallclock_timer = WallClockTimer::start();
    let mut child = command.spawn()?;

    #[cfg(windows)]
    let cpu_timer = {
        // SAFETY: We created a suspended process
        unsafe { self::windows_timer::CPUTimer::start_suspended_process(&child) }
    };

    if let Some(output) = child.stdout.take() {
        // Handle CommandOutputPolicy::Pipe
        discard(output);
    }

    #[cfg(target_os = "macos")]
    let (time_wall_clock, hardware_counters) =
        if !_collection.counters.is_empty() && macos_counters::wait(&mut child).is_ok() {
            // Stop timing before querying counters, but leave the child available for wait4.
            (
                Some(wallclock_timer.stop()),
                macos_counters::read(child.id(), &_collection.counters),
            )
        } else {
            (None, Default::default())
        };
    let (time_user, time_system, memory_peak_resident, exit_status) = cpu_timer.stop(child)?;
    #[cfg(target_os = "macos")]
    let time_wall_clock = time_wall_clock.unwrap_or_else(|| wallclock_timer.stop());
    #[cfg(not(target_os = "macos"))]
    let time_wall_clock = wallclock_timer.stop();

    // Compare peak memory with hyperfine's own, outside the timed region.
    #[cfg(target_os = "linux")]
    let memory_unreliable = _collection.check_memory
        && memory_peak_resident.is_some_and(|peak| {
            peak_is_unreliable(
                peak.get::<crate::quantity::byte>(),
                crate::util::linux::own_peak_resident(),
            )
        });
    #[cfg(not(target_os = "linux"))]
    let memory_unreliable = false;

    #[cfg(target_os = "linux")]
    let hardware_counters = counters
        .map(linux_counters::CounterGroup::read)
        .unwrap_or_default();
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let hardware_counters = Default::default();

    Ok(Measurement {
        time_wall_clock,
        time_cpu: time_user + time_system,
        time_user,
        time_system,
        memory_peak_resident,
        memory_unreliable,
        hardware_counters,
        exit_status,
    })
}

/// Whether a command's peak resident memory in bytes may be wrong because it
/// is at or below hyperfine's own peak. On Linux, exec carries the spawning
/// process's peak into the child, and the kernel reads RSS counters
/// approximately, so such small peaks may be too high or too low. A peak
/// that can't be compared counts as reliable.
#[cfg(target_os = "linux")]
fn peak_is_unreliable(peak: f64, own_peak: Option<u64>) -> bool {
    own_peak.is_some_and(|own_peak| peak <= own_peak as f64)
}

/// Tests for flagging unreliable measurements.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Peaks at or below hyperfine's own are flagged, unless it is unknown.
    #[test]
    fn flags_peaks_at_or_below_hyperfines_own() {
        let own = Some(3 << 20);
        assert!(peak_is_unreliable(1.0, own));
        assert!(peak_is_unreliable(f64::from(3 << 20), own));
        assert!(!peak_is_unreliable(f64::from(3 << 20) + 1.0, own));
        assert!(!peak_is_unreliable(0.0, None));
    }
}
