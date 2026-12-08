#![forbid(unsafe_code)]
//! SigmaOS-hdd: real disk inventory and health (smartctl/lsblk).
//!
//! Enumerates block devices via `lsblk -b -P -o ...`, reads SMART
//! health via `smartctl -H/-A/-i`, and reports capacity/rotation/
//! filesystem usage. Env-overridable binaries for tests.
//!
//! Env: SIGMAOS_LSBLK, SIGMAOS_SMARTCTL, SIGMAOS_DF.

use std::fmt;
use std::process::Command;

/// A block device from lsblk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDevice {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub type_: String, // disk|part|rom
    pub fstype: Option<String>,
    pub mountpoint: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub rota: Option<bool>,   // true = rotational (HDD), false = SSD
    pub tran: Option<String>, // sata|nvme|usb...
}

/// SMART health attributes (subset of `smartctl -A`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmartHealth {
    pub overall: Option<String>,  // PASSED/FAILED
    pub temperature: Option<u32>, // Celsius
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub wear_leveling_count: Option<u64>, // NVMe percentage used / wear
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub offline_uncorrectable: Option<u64>,
    pub crc_errors: Option<u64>,
}

#[derive(Debug)]
pub enum DiskError {
    Io(std::io::Error),
    Cmd(String),
    Parse(String),
}

impl fmt::Display for DiskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Cmd(m) => write!(f, "{m}"),
            Self::Parse(m) => write!(f, "parse error: {m}"),
        }
    }
}

impl std::error::Error for DiskError {}

impl From<std::io::Error> for DiskError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

fn bin(env: &str, default: &str) -> String {
    std::env::var(env).unwrap_or_else(|_| default.into())
}

fn run(b: &str, args: &[&str]) -> Result<String, DiskError> {
    let out = Command::new(b).args(args).output()?;
    if !out.status.success() {
        return Err(DiskError::Cmd(format!(
            "{b} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Parse `lsblk -b -P -O` output lines like:
/// `NAME="sda" PATH="/dev/sda" SIZE="500107862016" TYPE="disk" FSTYPE="" MOUNTPOINT="" MODEL="..." SERIAL="..." ROTA="1" TRAN="sata"`
/// KEY="VALUE" pairs; values may be empty or contain spaces.
pub fn parse_lsblk_pairs(text: &str) -> Vec<std::collections::BTreeMap<String, String>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let mut map = std::collections::BTreeMap::new();
        let bytes = t.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            // skip spaces
            while i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
            // read KEY until '='
            let ks = i;
            while i < bytes.len() && bytes[i] != b'=' {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let key = &t[ks..i];
            i += 1; // skip '='
                    // expect '"'
            if i >= bytes.len() || bytes[i] != b'"' {
                // unquoted value until space
                let vs = i;
                while i < bytes.len() && bytes[i] != b' ' {
                    i += 1;
                }
                map.insert(key.to_string(), t[vs..i].to_string());
                continue;
            }
            i += 1;
            let vs = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            map.insert(key.to_string(), t[vs..i].to_string());
            i += 1; // skip closing quote
        }
        if !map.is_empty() {
            out.push(map);
        }
    }
    out
}

fn opt(map: &std::collections::BTreeMap<String, String>, k: &str) -> Option<String> {
    map.get(k).filter(|v| !v.is_empty()).cloned()
}

/// Block devices (whole disks and partitions), lsblk-driven.
pub fn list_devices() -> Result<Vec<BlockDevice>, DiskError> {
    let lsblk = bin("SIGMAOS_LSBLK", "lsblk");
    let text = run(
        &lsblk,
        &[
            "-b",
            "-P",
            "-o",
            "NAME,PATH,SIZE,TYPE,FSTYPE,MOUNTPOINT,MODEL,SERIAL,ROTA,TRAN",
        ],
    )?;
    let mut out = Vec::new();
    for m in parse_lsblk_pairs(&text) {
        let name = opt(&m, "NAME").unwrap_or_default();
        let path = opt(&m, "PATH").unwrap_or_else(|| format!("/dev/{name}"));
        let size = opt(&m, "SIZE").and_then(|s| s.parse().ok()).unwrap_or(0);
        out.push(BlockDevice {
            name,
            path,
            size_bytes: size,
            type_: opt(&m, "TYPE").unwrap_or_default(),
            fstype: opt(&m, "FSTYPE"),
            mountpoint: opt(&m, "MOUNTPOINT"),
            model: opt(&m, "MODEL"),
            serial: opt(&m, "SERIAL"),
            rota: opt(&m, "ROTA")
                .and_then(|v| v.parse::<u8>().ok())
                .map(|v| v == 1),
            tran: opt(&m, "TRAN"),
        });
    }
    Ok(out)
}

/// Only whole disks (TYPE="disk").
pub fn disks() -> Result<Vec<BlockDevice>, DiskError> {
    Ok(list_devices()?
        .into_iter()
        .filter(|d| d.type_ == "disk")
        .collect())
}

/// SMART health for a device path (/dev/sdX or /dev/nvme0n1).
pub fn smart_health(dev: &str) -> Result<SmartHealth, DiskError> {
    let ctl = bin("SIGMAOS_SMARTCTL", "smartctl");
    // Fail fast if smartctl is absent rather than reporting "unknown".
    Command::new(&ctl)
        .arg("--version")
        .output()
        .map_err(|e| DiskError::Cmd(format!("smartctl unavailable: {e}")))?;
    let mut h = SmartHealth::default();
    // -H overall, -A attributes, -i identity (NVMe percentage used).
    let health = run(&ctl, &["-H", dev]).unwrap_or_default();
    for line in health.lines() {
        let t = line.trim();
        if t.contains("PASSED") {
            h.overall = Some("PASSED".into());
        } else if t.contains("FAILED") {
            h.overall = Some("FAILED".into());
        }
    }
    let attrs = run(&ctl, &["-A", dev]).unwrap_or_default();
    for line in attrs.lines() {
        let t = line.trim();
        // ATA: "  5 Reallocated_Sector_Ct   0x0033   100   100   ..."
        // NVMe smartctl -A gives different log; also try -l devstat? Keep
        // to common attribute names.
        let fields: Vec<&str> = t.split_whitespace().collect();
        if fields.len() < 4 {
            continue;
        }
        let name = fields[1];
        // raw value is typically second-to-last or last numeric.
        let nums: Vec<u64> = fields[2..].iter().filter_map(|f| f.parse().ok()).collect();
        let raw = nums.last().copied();
        match name {
            "Temperature_Celsius" | "Airflow_Temperature_Cel" => {
                h.temperature = raw.map(|v| v as u32);
            }
            "Power_On_Hours" => h.power_on_hours = raw,
            "Power_Cycle_Count" => h.power_cycles = raw,
            "Reallocated_Sector_Ct" => h.reallocated_sectors = raw,
            "Current_Pending_Sector" => h.pending_sectors = raw,
            "Offline_Uncorrectable" => h.offline_uncorrectable = raw,
            "UDMA_CRC_Error_Count" => h.crc_errors = raw,
            _ => {}
        }
    }
    // NVMe: smartctl -A prints "Percentage Used: N%" etc.
    for line in attrs.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Percentage Used:") {
            h.wear_leveling_count = rest.trim().trim_end_matches('%').parse().ok();
        }
        if let Some(rest) = t.strip_prefix("Temperature:") {
            // "Temperature:  40 Celsius"
            let num: Option<u64> = rest.split_whitespace().next().and_then(|s| s.parse().ok());
            if let Some(v) = num {
                h.temperature = Some(v as u32);
            }
        }
        if let Some(rest) = t.strip_prefix("Power On Hours:") {
            h.power_on_hours = rest.split_whitespace().next().and_then(|s| s.parse().ok());
        }
        if let Some(rest) = t.strip_prefix("Power Cycles:") {
            h.power_cycles = rest.split_whitespace().next().and_then(|s| s.parse().ok());
        }
    }
    Ok(h)
}

/// Human-readable size.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_lsblk_pairs() {
        let text = "NAME=\"sda\" PATH=\"/dev/sda\" SIZE=\"500107862016\" TYPE=\"disk\" FSTYPE=\"\" MOUNTPOINT=\"\" MODEL=\"Samsung SSD\" SERIAL=\"ABC\" ROTA=\"0\" TRAN=\"sata\"\n\
                    NAME=\"sda1\" PATH=\"/dev/sda1\" SIZE=\"1048576\" TYPE=\"part\" FSTYPE=\"vfat\" MOUNTPOINT=\"/boot\" MODEL=\"\" SERIAL=\"\" ROTA=\"0\" TRAN=\"\"\n";
        let v = parse_lsblk_pairs(text);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].get("NAME").unwrap(), "sda");
        assert_eq!(v[0].get("MODEL").unwrap(), "Samsung SSD");
        assert_eq!(v[1].get("FSTYPE").unwrap(), "vfat");
        assert_eq!(v[1].get("MOUNTPOINT").unwrap(), "/boot");
    }

    #[test]
    fn test_human_size() {
        assert_eq!(human_size(500), "500 B");
        assert_eq!(human_size(2048), "2.0 KiB");
        assert_eq!(human_size(500107862016), "465.8 GiB");
    }
}
