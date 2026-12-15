#![forbid(unsafe_code)]
//! SigmaOS-hdd CLI — disk inventory + SMART health.
//!
//!   hdd list                 Block devices (lsblk)
//!   hdd disks                Whole disks only
//!   hdd smart DEV            SMART health for /dev/X
//!   hdd health               SMART health for all disks
//!
//! Env: SIGMAOS_LSBLK, SIGMAOS_SMARTCTL.

use std::process::ExitCode;

use hdd::{disks, human_size, list_devices, smart_health};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-hdd: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-hdd <command>\n\
         \n\
         commands:\n\
         \x20 list\n\
         \x20 disks\n\
         \x20 smart DEV\n\
         \x20 health";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn print_device(d: &hdd::BlockDevice) {
    let kind = if d.rota == Some(true) {
        "HDD"
    } else if d.rota == Some(false) {
        "SSD"
    } else {
        "?"
    };
    println!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        d.name,
        human_size(d.size_bytes),
        d.type_,
        kind,
        d.model.clone().unwrap_or_default(),
        d.mountpoint.clone().unwrap_or_default()
    );
}

fn print_health(dev: &str) {
    match smart_health(dev) {
        Ok(h) => {
            println!("{}: {}", dev, h.overall.as_deref().unwrap_or("unknown"));
            if let Some(t) = h.temperature {
                println!("  temp: {}°C", t);
            }
            if let Some(hs) = h.power_on_hours {
                println!("  power-on hours: {}", hs);
            }
            if let Some(w) = h.wear_leveling_count {
                println!("  wear used: {}%", w);
            }
            if let Some(r) = h.reallocated_sectors {
                println!("  reallocated sectors: {}", r);
            }
            if let Some(p) = h.pending_sectors {
                println!("  pending sectors: {}", p);
            }
        }
        Err(e) => println!("{}: {}", dev, e),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        help();
    }
    match args[0].as_str() {
        "list" => match list_devices() {
            Ok(devs) => {
                for d in devs {
                    print_device(&d);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "disks" => match disks() {
            Ok(devs) => {
                for d in devs {
                    print_device(&d);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "smart" => {
            let Some(dev) = args.get(1) else { usage() };
            match smart_health(dev) {
                Ok(h) => {
                    println!("{}: {}", dev, h.overall.as_deref().unwrap_or("unknown"));
                    if let Some(t) = h.temperature {
                        println!("  temp: {}°C", t);
                    }
                    if let Some(hs) = h.power_on_hours {
                        println!("  power-on hours: {}", hs);
                    }
                    if let Some(w) = h.wear_leveling_count {
                        println!("  wear used: {}%", w);
                    }
                    if let Some(r) = h.reallocated_sectors {
                        println!("  reallocated sectors: {}", r);
                    }
                    if let Some(p) = h.pending_sectors {
                        println!("  pending sectors: {}", p);
                    }
                    if let Some(c) = h.crc_errors {
                        println!("  CRC errors: {}", c);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "health" => match disks() {
            Ok(devs) => {
                for d in devs {
                    print_health(&d.path);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        _ => usage(),
    }
}
