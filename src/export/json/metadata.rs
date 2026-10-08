use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct Metadata {
    hyperfine_version: &'static str,
    /// The command line that hyperfine ran with, starting with its own path.
    arguments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    pub platform: Platform,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            hyperfine_version: env!("CARGO_PKG_VERSION"),
            arguments: std::env::args_os()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect(),
            start_time: utc_now(),
            platform: Platform::detect(),
        }
    }
}

fn utc_now() -> Option<String> {
    use std::{fmt::Write, time::SystemTime};

    let now = SystemTime::now();
    now.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let mut timestamp = String::new();
    write!(&mut timestamp, "{}", humantime::format_rfc3339_seconds(now)).ok()?;
    Some(timestamp)
}

#[derive(Debug, Default, Serialize)]
pub(super) struct Platform {
    #[serde(skip_serializing_if = "Option::is_none")]
    os: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    architecture: Option<String>,
    /// The kernel release, such as `6.8.0-45-generic`.
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel: Option<String>,
    /// The CPU model, such as `AMD Ryzen 9 9950X3D 16-Core Processor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<String>,
    /// The host's online logical CPUs, regardless of hyperfine's CPU affinity
    /// or cgroup limits.
    #[serde(skip_serializing_if = "Option::is_none")]
    logical_cpus: Option<usize>,
}

impl Platform {
    fn detect() -> Self {
        use platform_info::{PlatformInfo, PlatformInfoAPI, UNameAPI};

        let Ok(info) = PlatformInfo::new() else {
            return Self::default();
        };
        // Windows reports only major.minor as its release, and the build
        // number as its version.
        let release = info.release().to_string_lossy();
        let kernel = if cfg!(windows) {
            format!("{release}.{}", info.version().to_string_lossy())
        } else {
            release.into_owned()
        };
        Self {
            os: Some(info.sysname().to_string_lossy().into_owned()),
            architecture: Some(info.machine().to_string_lossy().into_owned()),
            kernel: Some(kernel),
            cpu: cpu_model(),
            logical_cpus: logical_cpus(),
        }
    }
}

/// Return the CPU model: the brand string that x86 CPUs report through CPUID,
/// or else what the operating system reports.
fn cpu_model() -> Option<String> {
    cpuid_brand_string().or_else(os_cpu_model)
}

/// Return the CPU model that the operating system reports, if it reports one.
fn os_cpu_model() -> Option<String> {
    #[cfg(target_os = "linux")]
    return crate::util::linux::cpu_model();
    #[cfg(target_os = "macos")]
    return crate::util::macos::sysctl_string("machdep.cpu.brand_string");
    #[allow(unreachable_code)]
    None
}

/// Return the brand string that an x86 CPU reports through CPUID.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn cpuid_brand_string() -> Option<String> {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::__cpuid;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::__cpuid;

    // The brand string spans three extended leaves, 16 bytes each.
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return None;
    }
    let mut bytes = Vec::with_capacity(48);
    for leaf in 0x8000_0002..=0x8000_0004 {
        let registers = __cpuid(leaf);
        for register in [registers.eax, registers.ebx, registers.ecx, registers.edx] {
            bytes.extend_from_slice(&register.to_le_bytes());
        }
    }
    let model = String::from_utf8_lossy(&bytes);
    let model = model.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!model.is_empty()).then(|| model.to_owned())
}

/// Return nothing: only x86 CPUs report a brand string.
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
fn cpuid_brand_string() -> Option<String> {
    None
}

/// Return the host's online logical CPUs. The portable calls don't mean that
/// everywhere: Rust's `available_parallelism` counts only the current
/// processor group on Windows, and musl's `sysconf` counts the CPUs that
/// hyperfine may run on.
fn logical_cpus() -> Option<usize> {
    #[cfg(target_os = "linux")]
    return crate::util::linux::online_cpus();
    #[cfg(target_os = "macos")]
    return crate::util::macos::sysctl_int("hw.logicalcpu")
        .filter(|&count| count > 0)
        .map(|count| count as usize);
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetActiveProcessorCount, ALL_PROCESSOR_GROUPS,
        };

        // SAFETY: GetActiveProcessorCount has no preconditions.
        let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        return (count > 0).then_some(count as usize);
    }
    #[allow(unreachable_code)]
    None
}
