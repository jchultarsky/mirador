//! How hard the GPU is working and how much memory it holds: who is asked, and
//! what their answers mean.
//!
//! `sysinfo` does not read GPUs, and no one interface does on every platform,
//! so each is asked the way it offers without administrator rights:
//!
//! - **macOS:** `ioreg` prints the statistics the GPU driver publishes. The
//!   `IOKit` call behind it needs `unsafe`, which this crate forbids.
//!   `powermetrics` says more and needs `sudo`.
//! - **AMD on Linux:** the `amdgpu` driver's files in `/sys`.
//! - **NVIDIA on Linux and Windows:** `nvidia-smi`, which comes with the driver.
//!
//! Anything else reports nothing here. A figure that is missing is never read
//! as zero: "no reading" and "idle" are the two answers the panel exists to
//! tell apart.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::limits::{Failure, Process, tidy};

/// One GPU, as its driver reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    /// Whole percent of the time it was busy.
    pub load: u8,
    /// Bytes in use, where the driver says.
    pub memory_used: Option<u64>,
    /// Bytes there are to use: the card's own, or on Apple silicon the
    /// machine's, since the GPU has none to itself.
    pub memory_total: Option<u64>,
}

/// Read every GPU that can be read; an empty list where there is none. Blocks
/// on another program, so it is a thread's job. `system_memory` is the
/// machine's own, in bytes.
pub fn read(system_memory: Option<u64>, stop: &AtomicBool) -> Result<Vec<Gpu>, Failure> {
    if cfg!(target_os = "macos") {
        // Only Apple silicon shares the machine's memory whole.
        let shared = system_memory.filter(|_| cfg!(target_arch = "aarch64"));
        let args = ["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"];
        return Ok(parse_ioreg(
            &output("/usr/sbin/ioreg", &args, stop)?,
            shared,
        ));
    }
    let mut gpus = if cfg!(target_os = "linux") {
        read_amdgpu(Path::new("/sys/class/drm"))
    } else {
        Vec::new()
    };
    let args = [
        "--query-gpu=name,utilization.gpu,memory.used,memory.total",
        "--format=csv,noheader,nounits",
    ];
    match output("nvidia-smi", &args, stop) {
        Ok(text) => gpus.extend(parse_nvidia(&text)),
        Err(Failure::Missing) => {}
        // Another card that did answer is worth more than this one's reason.
        Err(why) if gpus.is_empty() => return Err(why),
        Err(_) => {}
    }
    Ok(gpus)
}

/// Everything a program prints, bounded as [`Process`] bounds it.
fn output(program: &str, args: &[&str], stop: &AtomicBool) -> Result<String, Failure> {
    let mut process = Process::start(program, args, true, stop)?;
    let mut text = String::new();
    while let Some(line) = process.line()? {
        text.push_str(&line);
    }
    Ok(text)
}

/// The GPUs in `ioreg`'s listing. Each entry opens with a line starting
/// `+-o`, and its figures are on one line, `"PerformanceStatistics" = {…}`.
///
/// The keys differ between drivers, so an entry without a load is left out.
fn parse_ioreg(text: &str, shared_memory: Option<u64>) -> Vec<Gpu> {
    let mut gpus = Vec::new();
    let mut name = None;
    let mut statistics = None;
    // A last header that is not there closes the last entry.
    for line in text.lines().chain(["+-o"]) {
        let line = line.trim_start_matches([' ', '|']);
        if line.starts_with("+-o") {
            let name = name.take().unwrap_or_else(|| "GPU".to_string());
            let Some(statistics) = statistics.take() else {
                continue;
            };
            let Some(load) = ioreg_number(statistics, "Device Utilization %") else {
                continue;
            };
            let in_system = ioreg_number(statistics, "In use system memory");
            gpus.push(Gpu {
                name,
                load: load.min(100) as u8,
                memory_used: ioreg_number(statistics, "vramUsedBytes").or(in_system),
                memory_total: in_system.and(shared_memory),
            });
        } else if let Some(model) = line.strip_prefix("\"model\" = ") {
            // A string, or on some Macs the same string as data: `<"…">`.
            name = model
                .split('"')
                .nth(1)
                .map(tidy)
                .filter(|name| !name.is_empty());
        } else if let Some(rest) = line.strip_prefix("\"PerformanceStatistics\" = ") {
            statistics = Some(rest);
        }
    }
    gpus
}

/// The number at `"key"=` in one of `ioreg`'s dictionaries.
fn ioreg_number(dictionary: &str, key: &str) -> Option<u64> {
    let (_, rest) = dictionary.split_once(&format!("\"{key}\"="))?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The cards the `amdgpu` driver runs, from the files it keeps for each. Other
/// drivers have no `gpu_busy_percent`, which is how theirs are passed over.
fn read_amdgpu(drm: &Path) -> Vec<Gpu> {
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut cards: Vec<_> = entries
        .flatten()
        .filter(|entry| {
            // `card0`, and not its outputs, `card0-DP-1`, whose `device` leads
            // back to the same card.
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("card"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|entry| entry.path().join("device"))
        .collect();
    cards.sort();
    cards
        .iter()
        .filter_map(|card| {
            let number = |file: &str| -> Option<u64> {
                std::fs::read_to_string(card.join(file))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            };
            Some(Gpu {
                name: "AMD GPU".to_string(),
                load: number("gpu_busy_percent")?.min(100) as u8,
                memory_used: number("mem_info_vram_used"),
                memory_total: number("mem_info_vram_total"),
            })
        })
        .collect()
}

/// The GPUs in `nvidia-smi`'s answer, a line each: name, percent, then MiB in
/// use and in all. A figure a card does not have reads `[N/A]`, as memory does
/// on the ones that share the machine's.
fn parse_nvidia(text: &str) -> Vec<Gpu> {
    const MIB: u64 = 1024 * 1024;
    text.lines()
        .filter_map(|line| {
            // From the right, so a comma in a name stays in the name.
            let mut fields = line.rsplitn(4, ',').map(str::trim);
            let total = fields.next()?.parse::<u64>().ok();
            let used = fields.next()?.parse::<u64>().ok();
            let load = fields.next()?.parse::<u64>().ok()?;
            Some(Gpu {
                name: tidy(fields.next()?),
                load: load.min(100) as u8,
                memory_used: used.map(|mib| mib.saturating_mul(MIB)),
                memory_total: total.map(|mib| mib.saturating_mul(MIB)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    /// What an M5 Max printed on 2026-12-25 while a local model was
    /// answering, cut to the lines around the figures.
    const IOREG: &str = r#"+-o AGXAcceleratorG17X  <class AGXAcceleratorG17X, id 0x1000006b4, registered, matched, active, busy 0 (5214 ms), retain 104>
    {
      "IOMatchedAtBoot" = Yes
      "PerformanceStatistics" = {"In use system memory (driver)"=0,"Alloc system memory"=33251213312,"Tiler Utilization %"=0,"recoveryCount"=0,"Renderer Utilization %"=98,"Device Utilization %"=99,"In use system memory"=22476013568}
      "model" = "Apple M5 Max"
      "gpu-core-count" = 40
    }

"#;

    #[test]
    fn apples_statistics_read_as_load_and_memory() {
        assert_eq!(
            parse_ioreg(IOREG, Some(68_719_476_736)),
            [Gpu {
                name: "Apple M5 Max".into(),
                load: 99,
                memory_used: Some(22_476_013_568),
                memory_total: Some(68_719_476_736),
            }]
        );
    }

    /// The keys vary by driver. A driver that does not report a load must not
    /// read as a GPU doing nothing, and neither entry may borrow the other's
    /// figures.
    #[test]
    fn a_gpu_without_a_load_is_left_out_rather_than_idle() {
        let two = format!(
            "+-o Other  <class Other>\n    {{\n      \"model\" = <\"Intel Iris\">\n      \
             \"PerformanceStatistics\" = {{\"vramUsedBytes\"=5}}\n    }}\n\n{IOREG}"
        );
        let gpus = parse_ioreg(&two, None);
        assert_eq!(gpus.len(), 1, "{gpus:?}");
        assert_eq!(gpus[0].name, "Apple M5 Max");
        assert_eq!(parse_ioreg("", None), []);
        assert_eq!(parse_ioreg("+-o Bare <class Bare>\n", None), []);
    }

    #[test]
    fn nvidia_cards_read_one_to_a_line() {
        let gpus = parse_nvidia(
            "NVIDIA GeForce RTX 4090, 87, 20480, 24564\r\nNVIDIA GB10, 12, [N/A], [N/A]\n\
             Old card, [N/A], 100, 200\nNo devices were found\n",
        );
        assert_eq!(
            gpus,
            [
                Gpu {
                    name: "NVIDIA GeForce RTX 4090".into(),
                    load: 87,
                    memory_used: Some(20_480 * 1024 * 1024),
                    memory_total: Some(24_564 * 1024 * 1024),
                },
                Gpu {
                    name: "NVIDIA GB10".into(),
                    load: 12,
                    memory_used: None,
                    memory_total: None,
                },
            ]
        );
    }

    #[test]
    fn amd_cards_are_found_among_the_other_entries() {
        let dir = TempDir::new("drm");
        for (card, busy) in [
            ("card1", Some("42\n")),
            ("card0", None),
            ("card1-DP-1", Some("9")),
        ] {
            let device = dir.join(card).join("device");
            std::fs::create_dir_all(&device).unwrap();
            if let Some(busy) = busy {
                std::fs::write(device.join("gpu_busy_percent"), busy).unwrap();
                std::fs::write(device.join("mem_info_vram_used"), "1000\n").unwrap();
                std::fs::write(device.join("mem_info_vram_total"), "4000\n").unwrap();
            }
        }
        assert_eq!(
            read_amdgpu(&dir),
            [Gpu {
                name: "AMD GPU".into(),
                load: 42,
                memory_used: Some(1000),
                memory_total: Some(4000),
            }]
        );
        assert_eq!(read_amdgpu(&dir.join("nowhere")), []);
    }
}
