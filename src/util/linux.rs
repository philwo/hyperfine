//! Facts about the Linux host and hyperfine's own process that affect
//! measurements.

use std::fs;

/// Return the number of online CPUs of the host, like the kernel's
/// `num_online_cpus()`, regardless of hyperfine's CPU affinity or cgroup
/// limits. Unlike `sysconf(_SC_NPROCESSORS_ONLN)`, which musl derives from
/// the affinity mask, this reads the kernel's list.
pub fn online_cpus() -> Option<usize> {
    count_cpu_list(&fs::read_to_string("/sys/devices/system/cpu/online").ok()?)
}

/// Count the CPUs in a list like `0-95,192-287`, the format of
/// `/sys/devices/system/cpu/online`. Returns `None` if the list is malformed.
fn count_cpu_list(list: &str) -> Option<usize> {
    let mut count = 0;
    for range in list.trim().split(',') {
        let (first, last) = match range.split_once('-') {
            Some((first, last)) => (first.parse::<usize>().ok()?, last.parse::<usize>().ok()?),
            None => {
                let cpu = range.parse::<usize>().ok()?;
                (cpu, cpu)
            }
        };
        count += last.checked_sub(first)? + 1;
    }
    Some(count)
}

/// Return the CPU model from `/proc/cpuinfo`, which some architectures, such
/// as arm64, leave out.
pub fn cpu_model() -> Option<String> {
    parse_cpu_model(&fs::read_to_string("/proc/cpuinfo").ok()?)
}

/// Parse the first `model name` line of `/proc/cpuinfo`.
fn parse_cpu_model(cpuinfo: &str) -> Option<String> {
    let (_, model) = cpuinfo
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim() == "model name")?;
    let model = model.trim();
    (!model.is_empty()).then(|| model.to_owned())
}

/// Return hyperfine's own peak resident memory in bytes, from `VmHWM` in
/// `/proc/self/status`.
pub fn own_peak_resident() -> Option<u64> {
    parse_vm_hwm(&fs::read_to_string("/proc/self/status").ok()?)
}

/// Parse the `VmHWM` line of a `/proc/<pid>/status` file, in bytes.
fn parse_vm_hwm(status: &str) -> Option<u64> {
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    let kibibytes = line.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()?;
    kibibytes.checked_mul(1024)
}

/// Parse the major and minor version of a kernel release like
/// `6.8.0-45-generic`.
fn kernel_version(release: &str) -> Option<(u32, u32)> {
    let mut parts = release.split(|c: char| !c.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// Return how many pages each CPU may add to or remove from a process's RSS
/// counters before the kernel folds them into the total, if the kernel
/// batches them. Since Linux 6.2, RSS counters are per-CPU counters with the
/// default batch, `max(32, 2 * online CPUs)`, and the peak that `wait4`
/// reports reads them without folding.
fn rss_batch_pages(kernel: (u32, u32), online_cpus: usize) -> Option<usize> {
    (kernel >= (6, 2)).then(|| (2 * online_cpus).max(32))
}

/// Return the online CPUs and the RSS counter batch in pages if the batch is
/// at least 1 MiB, which makes small peaks approximate on this host.
pub fn coarse_rss_batch() -> Option<(usize, usize)> {
    use platform_info::{PlatformInfo, PlatformInfoAPI, UNameAPI};

    let info = PlatformInfo::new().ok()?;
    let kernel = kernel_version(&info.release().to_string_lossy())?;
    let cpus = online_cpus()?;
    let pages = rss_batch_pages(kernel, cpus)?;
    // SAFETY: sysconf has no preconditions.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    (page_size > 0 && pages * page_size as usize >= 1 << 20).then_some((cpus, pages))
}

/// Tests for parsing host facts.
#[cfg(test)]
mod tests {
    use super::*;

    /// CPU lists count single CPUs and ranges, with or without gaps.
    #[test]
    fn counts_cpu_lists() {
        assert_eq!(count_cpu_list("0"), Some(1));
        assert_eq!(count_cpu_list("0-31\n"), Some(32));
        assert_eq!(count_cpu_list("0-95,192-287\n"), Some(192));
        assert_eq!(count_cpu_list("0,2,4-5"), Some(4));
        for malformed in ["", "\n", "a", "3-1", "0-", "-1", "0,,1", "0-1-2"] {
            assert_eq!(count_cpu_list(malformed), None, "{:?}", malformed);
        }
    }

    /// The CPU model is the first model name, without padding.
    #[test]
    fn parses_cpu_models() {
        let cpuinfo = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel\t\t: 68\n\
                       model name\t: AMD Ryzen 9 9950X3D 16-Core Processor\n\n\
                       processor\t: 1\nmodel name\t: Other\n";
        assert_eq!(
            parse_cpu_model(cpuinfo).as_deref(),
            Some("AMD Ryzen 9 9950X3D 16-Core Processor")
        );
        // arm64 kernels list implementers and parts instead.
        let arm = "processor\t: 0\nBogoMIPS\t: 50.00\nCPU implementer\t: 0x41\n";
        assert_eq!(parse_cpu_model(arm), None);
        assert_eq!(parse_cpu_model("model name\t:  \n"), None);
    }

    /// VmHWM is read in kibibytes and returned in bytes.
    #[test]
    fn parses_peak_resident_memory() {
        let status =
            "Name:\thyperfine\nVmPeak:\t   10000 kB\nVmHWM:\t    3584 kB\nVmRSS:\t 3000 kB\n";
        assert_eq!(parse_vm_hwm(status), Some(3584 * 1024));
        assert_eq!(parse_vm_hwm("Name:\thyperfine\n"), None);
        assert_eq!(parse_vm_hwm("VmHWM:\t  many kB\n"), None);
        assert_eq!(parse_vm_hwm("VmHWM:\t  3584 pages\n"), None);
    }

    /// Kernel releases yield their major and minor version.
    #[test]
    fn parses_kernel_versions() {
        assert_eq!(kernel_version("7.2.9-1-cachyos"), Some((7, 2)));
        assert_eq!(kernel_version("6.8.0-45-generic"), Some((6, 8)));
        assert_eq!(kernel_version("6.10"), Some((6, 10)));
        assert_eq!(kernel_version("unknown"), None);
    }

    /// The batch applies from Linux 6.2 and grows with the CPU count.
    #[test]
    fn computes_rss_batches() {
        assert_eq!(rss_batch_pages((6, 1), 384), None);
        assert_eq!(rss_batch_pages((5, 15), 384), None);
        assert_eq!(rss_batch_pages((6, 2), 384), Some(768));
        assert_eq!(rss_batch_pages((7, 2), 288), Some(576));
        assert_eq!(rss_batch_pages((7, 2), 8), Some(32));
    }
}
