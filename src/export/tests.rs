use super::Exporter;
use crate::benchmark::benchmark_result::BenchmarkResult;
use crate::benchmark::measurement::{HardwareCounters, Measurement, Measurements};
use crate::export::asciidoc::AsciidocExporter;
use crate::export::markdown::MarkdownExporter;
use crate::export::orgmode::OrgmodeExporter;
use crate::metric::{MetricSelection, Unit};
use crate::quantity::{byte, second, Information, Time, Zero};
use std::collections::BTreeMap;
use std::process::ExitStatus;

fn get_output<E: Exporter + Default>(results: &[BenchmarkResult], unit: Option<Unit>) -> String {
    let exporter = E::default();
    String::from_utf8(
        exporter
            .serialize(
                results,
                &[MetricSelection {
                    unit,
                    ..MetricSelection::default()
                }],
            )
            .unwrap(),
    )
    .unwrap()
}

/// Ensure the makrup output includes the table header and the multiple
/// benchmark results as a table. The list of actual times is not included
/// in the output.
///
/// This also demonstrates that the first entry's units (ms) are used to set
/// the units for all entries when the time unit is not specified.
#[test]
fn test_markup_export_auto_ms() {
    let results = [
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 0.1"),
            name: None,
            display_name: String::from("sleep 0.1"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(0.09),
                    time_cpu: Time::new::<second>(0.09),
                    time_user: Time::new::<second>(0.09),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.10),
                    time_cpu: Time::new::<second>(0.10),
                    time_user: Time::new::<second>(0.10),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.14),
                    time_cpu: Time::new::<second>(0.14),
                    time_user: Time::new::<second>(0.14),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 2"),
            name: None,
            display_name: String::from("sleep 2"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(2.0),
                    time_cpu: Time::new::<second>(2.0),
                    time_user: Time::new::<second>(2.0),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(3.0),
                    time_cpu: Time::new::<second>(3.0),
                    time_user: Time::new::<second>(3.0),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(4.0),
                    time_cpu: Time::new::<second>(4.0),
                    time_user: Time::new::<second>(4.0),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
    ];

    insta::assert_snapshot!(get_output::<MarkdownExporter>(&results, None), @"
    | Command | Mean Wall Time [ms] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `sleep 0.1` | 110.0 ± 26.5 |  |  |
    | `sleep 2` | 3000.0 ± 1000.0 | +2627.3% [+1043.3% … +5257.3%] | (27.3x slower) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");

    insta::assert_snapshot!(get_output::<AsciidocExporter>(&results, None), @r#"
    [cols="<,>,>,<"]
    |===
    | Command
    | Mean Wall Time [ms]
    | Δ (95% CI)
    | Factor

    | `sleep 0.1`
    | 110.0 ± 26.5
    |
    |

    | `sleep 2`
    | 3000.0 ± 1000.0
    | +2627.3% [+1043.3% … +5257.3%]
    | (27.3x slower)
    |===

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    "#);

    insta::assert_snapshot!(get_output::<OrgmodeExporter>(&results, None), @"
    | Command  |  Mean Wall Time [ms] |  Δ (95% CI) |  Factor |
    |--+--+--+--|
    | =sleep 0.1=  |  110.0 ± 26.5 |   |   |
    | =sleep 2=  |  3000.0 ± 1000.0 |  +2627.3% [+1043.3% … +5257.3%] |  (27.3x slower) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");
}

/// This (again) demonstrates that the first entry's units (s) are used to set
/// the units for all entries when the time unit is not given.
#[test]
fn test_markup_export_auto_s() {
    let results = [
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 2"),
            name: None,
            display_name: String::from("sleep 2"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(2.1),
                    time_cpu: Time::new::<second>(2.1),
                    time_user: Time::new::<second>(2.1),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(2.2),
                    time_cpu: Time::new::<second>(2.2),
                    time_user: Time::new::<second>(2.2),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(2.3),
                    time_cpu: Time::new::<second>(2.3),
                    time_user: Time::new::<second>(2.3),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 0.1"),
            name: None,
            display_name: String::from("sleep 0.1"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(0.1),
                    time_cpu: Time::new::<second>(0.1),
                    time_user: Time::new::<second>(0.1),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.2),
                    time_cpu: Time::new::<second>(0.2),
                    time_user: Time::new::<second>(0.2),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.3),
                    time_cpu: Time::new::<second>(0.3),
                    time_user: Time::new::<second>(0.3),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
    ];

    insta::assert_snapshot!(get_output::<MarkdownExporter>(&results, None), @"
    | Command | Mean Wall Time [s] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `sleep 2` | 2.200 ± 0.100 |  |  |
    | `sleep 0.1` | 0.200 ± 0.100 | -90.9% [-100.0% … -79.6%] | (11.0x faster) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");

    insta::assert_snapshot!(get_output::<AsciidocExporter>(&results, None), @r#"
    [cols="<,>,>,<"]
    |===
    | Command
    | Mean Wall Time [s]
    | Δ (95% CI)
    | Factor

    | `sleep 2`
    | 2.200 ± 0.100
    |
    |

    | `sleep 0.1`
    | 0.200 ± 0.100
    | -90.9% [-100.0% … -79.6%]
    | (11.0x faster)
    |===

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    "#);

    insta::assert_snapshot!(get_output::<OrgmodeExporter>(&results, None), @"
    | Command  |  Mean Wall Time [s] |  Δ (95% CI) |  Factor |
    |--+--+--+--|
    | =sleep 2=  |  2.200 ± 0.100 |   |   |
    | =sleep 0.1=  |  0.200 ± 0.100 |  -90.9% [-100.0% … -79.6%] |  (11.0x faster) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");
}

/// This (again) demonstrates that the given time unit (ms) is used to set
/// the units for all entries.
#[test]
fn test_markup_export_manual_ms() {
    let timing_results = [
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 2"),
            name: None,
            display_name: String::from("sleep 2"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(2.1),
                    time_cpu: Time::new::<second>(2.1),
                    time_user: Time::new::<second>(2.1),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(2.2),
                    time_cpu: Time::new::<second>(2.2),
                    time_user: Time::new::<second>(2.2),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(2.3),
                    time_cpu: Time::new::<second>(2.3),
                    time_user: Time::new::<second>(2.3),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 0.1"),
            name: None,
            display_name: String::from("sleep 0.1"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(0.1),
                    time_cpu: Time::new::<second>(0.1),
                    time_user: Time::new::<second>(0.1),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.2),
                    time_cpu: Time::new::<second>(0.2),
                    time_user: Time::new::<second>(0.2),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.3),
                    time_cpu: Time::new::<second>(0.3),
                    time_user: Time::new::<second>(0.3),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
    ];

    insta::assert_snapshot!(get_output::<MarkdownExporter>(&timing_results, Some(Unit { symbol: "ms", scale: 0.001 })), @"
    | Command | Mean Wall Time [ms] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `sleep 2` | 2200.0 ± 100.0 |  |  |
    | `sleep 0.1` | 200.0 ± 100.0 | -90.9% [-100.0% … -79.6%] | (11.0x faster) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");

    insta::assert_snapshot!(get_output::<AsciidocExporter>(&timing_results, Some(Unit { symbol: "ms", scale: 0.001 })), @r#"
    [cols="<,>,>,<"]
    |===
    | Command
    | Mean Wall Time [ms]
    | Δ (95% CI)
    | Factor

    | `sleep 2`
    | 2200.0 ± 100.0
    |
    |

    | `sleep 0.1`
    | 200.0 ± 100.0
    | -90.9% [-100.0% … -79.6%]
    | (11.0x faster)
    |===

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    "#);

    insta::assert_snapshot!(get_output::<OrgmodeExporter>(&timing_results, Some(Unit { symbol: "ms", scale: 0.001 })), @"
    | Command  |  Mean Wall Time [ms] |  Δ (95% CI) |  Factor |
    |--+--+--+--|
    | =sleep 2=  |  2200.0 ± 100.0 |   |   |
    | =sleep 0.1=  |  200.0 ± 100.0 |  -90.9% [-100.0% … -79.6%] |  (11.0x faster) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");
}

/// The given time unit (s) is used to set the units for all entries.
#[test]
fn test_markup_export_manual_s() {
    let results = [
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 2"),
            name: None,
            display_name: String::from("sleep 2"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(2.01),
                    time_cpu: Time::new::<second>(2.01),
                    time_user: Time::new::<second>(2.01),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(2.02),
                    time_cpu: Time::new::<second>(2.02),
                    time_user: Time::new::<second>(2.02),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(2.03),
                    time_cpu: Time::new::<second>(2.03),
                    time_user: Time::new::<second>(2.03),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
        BenchmarkResult {
            environment: BTreeMap::new(),
            command: String::from("sleep 0.1"),
            name: None,
            display_name: String::from("sleep 0.1"),
            measurements: Measurements::new(vec![
                Measurement {
                    time_wall_clock: Time::new::<second>(0.11),
                    time_cpu: Time::new::<second>(0.11),
                    time_user: Time::new::<second>(0.11),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.12),
                    time_cpu: Time::new::<second>(0.12),
                    time_user: Time::new::<second>(0.12),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
                Measurement {
                    time_wall_clock: Time::new::<second>(0.13),
                    time_cpu: Time::new::<second>(0.13),
                    time_user: Time::new::<second>(0.13),
                    time_system: Time::zero(),
                    memory_peak_resident: Some(Information::new::<byte>(1024.)),
                    memory_unreliable: false,
                    hardware_counters: Default::default(),
                    exit_status: ExitStatus::default(),
                },
            ]),
            parameters: BTreeMap::new(),
        },
    ];

    insta::assert_snapshot!(get_output::<MarkdownExporter>(&results, Some(Unit { symbol: "s", scale: 1.0 })), @"
    | Command | Mean Wall Time [s] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `sleep 2` | 2.020 ± 0.010 |  |  |
    | `sleep 0.1` | 0.120 ± 0.010 | -94.1% [-95.3% … -92.8%] | (16.8x faster) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");

    insta::assert_snapshot!(get_output::<AsciidocExporter>(&results, Some(Unit { symbol: "s", scale: 1.0 })), @r#"
    [cols="<,>,>,<"]
    |===
    | Command
    | Mean Wall Time [s]
    | Δ (95% CI)
    | Factor

    | `sleep 2`
    | 2.020 ± 0.010
    |
    |

    | `sleep 0.1`
    | 0.120 ± 0.010
    | -94.1% [-95.3% … -92.8%]
    | (16.8x faster)
    |===

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    "#);
}

/// Return a benchmark result whose runs counted the given instructions.
fn counted(command: &str, instructions: &[u64]) -> BenchmarkResult {
    BenchmarkResult {
        command: command.to_owned(),
        display_name: command.to_owned(),
        measurements: Measurements::new(
            instructions
                .iter()
                .map(|&count| Measurement {
                    hardware_counters: HardwareCounters {
                        instructions: Some(count),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
        ),
        ..Default::default()
    }
}

/// A counter column keeps one unit, so rows of very different magnitudes get
/// as many decimals as their four significant digits need.
#[test]
fn test_markup_export_counters_of_different_magnitudes() {
    let results = [
        counted("large", &[1_500_000_000, 1_502_000_000]),
        counted("small", &[1_523, 1_525]),
    ];
    let exporter = MarkdownExporter::default();
    let metrics = MetricSelection::parse_list("instructions").unwrap();
    let output = String::from_utf8(exporter.serialize(&results, &metrics).unwrap()).unwrap();
    insta::assert_snapshot!(output, @"
    | Command | Mean Instructions [G] | Δ (95% CI) | Factor |
    |:---|---:|---:|:---|
    | `large` | 1.501 ± 0.001 |  |  |
    | `small` | 0.000001524 ± 0.000000001 | -100.0% | (984908.1x less) |

    Δ: change of the mean vs. the first command [95% CI]; significant (Welch's t-test, p < 0.05) if the CI excludes 0.
    ");
}
