//! Full hardware listing for the "Hardware auslesen" dialog.
//!
//! Everything is read without privileges from sysfs, procfs and the hwdata ID databases.
//! Serial numbers, UUIDs, MAC addresses and asset tags are never read into the model.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HardwareReport {
    pub machine: MachineInfo,
    pub cpu: CpuDetails,
    pub memory: MemoryDetails,
    /// All other devices, grouped by [`HardwareCategory`] in the UI.
    pub devices: Vec<HardwareDevice>,
    #[ts(type = "number")]
    pub collected_at: Timestamp,
}

/// System, mainboard and firmware (DMI). Placeholder strings of the vendors
/// (`To Be Filled By O.E.M.`, `System Product Name`, …) are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MachineInfo {
    pub system_vendor: Option<String>,
    pub system_product: Option<String>,
    pub system_version: Option<String>,
    pub board_vendor: Option<String>,
    pub board_name: Option<String>,
    pub board_version: Option<String>,
    pub firmware_vendor: Option<String>,
    pub firmware_version: Option<String>,
    pub firmware_date: Option<String>,
    /// Chassis kind as a tag (`desktop`, `laptop`, `tower`, …), see [`chassis_tag`].
    pub chassis: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CacheInfo {
    pub level: u8,
    /// `Data`, `Instruction` or `Unified`.
    pub kind: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
    /// Number of logical CPUs sharing one instance.
    pub shared_by: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CpuDetails {
    pub model: String,
    pub vendor: Option<String>,
    pub family: Option<u32>,
    pub model_number: Option<u32>,
    pub stepping: Option<u32>,
    pub microcode: Option<String>,
    pub sockets: u32,
    pub cores: u32,
    pub threads: u32,
    pub max_mhz: Option<u32>,
    pub min_mhz: Option<u32>,
    pub caches: Vec<CacheInfo>,
    pub isa_level: Option<String>,
    /// `VT-x` or `AMD-V` when the CPU reports it.
    pub virtualization: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MemoryDetails {
    #[ts(type = "number")]
    pub total_bytes: u64,
    #[ts(type = "number")]
    pub swap_total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HardwareCategory {
    Gpu,
    Display,
    Storage,
    Network,
    Audio,
    Usb,
    Input,
    Power,
    /// PCI devices that fit no other category (bridges, controllers, …).
    Pci,
}

/// Label of a detail; the UI translates it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DetailKey {
    Class,
    Subsystem,
    Revision,
    PciLink,
    Vram,
    DriverVersion,
    Firmware,
    Size,
    Transport,
    Media,
    Removable,
    Interface,
    Connection,
    Speed,
    State,
    UsbVersion,
    /// Preferred mode from the EDID (`3840 × 2160 @ 60 Hz`).
    PreferredMode,
    ScreenSize,
    ManufactureYear,
    InputKind,
    Capacity,
    Health,
    Technology,
    Cycles,
    Status,
    Scope,
}

/// Value of a detail. `tag` values are fixed words the UI translates (`ssd`, `wifi`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
#[ts(export)]
pub enum DetailValue {
    Text(String),
    Bytes(#[ts(type = "number")] u64),
    Flag(bool),
    Tag(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HardwareDetail {
    pub key: DetailKey,
    pub value: DetailValue,
}

impl HardwareDetail {
    pub fn text(key: DetailKey, value: impl Into<String>) -> Self {
        Self {
            key,
            value: DetailValue::Text(value.into()),
        }
    }

    pub fn tag(key: DetailKey, value: impl Into<String>) -> Self {
        Self {
            key,
            value: DetailValue::Tag(value.into()),
        }
    }

    pub fn bytes(key: DetailKey, value: u64) -> Self {
        Self {
            key,
            value: DetailValue::Bytes(value),
        }
    }

    pub fn flag(key: DetailKey, value: bool) -> Self {
        Self {
            key,
            value: DetailValue::Flag(value),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HardwareDevice {
    pub category: HardwareCategory,
    pub name: String,
    pub vendor: Option<String>,
    pub driver: Option<String>,
    /// Bus IDs (`pci 10de:2204`, `usb 046d:c339`); never serial numbers.
    pub ids: Option<String>,
    /// Bus or location (`PCI 0000:01:00.0`, `USB 1-4`, `DP-1`, `nvme0n1`).
    pub location: Option<String>,
    pub details: Vec<HardwareDetail>,
}

/// Tag for a DMI chassis type number (SMBIOS 3.x, table 17).
pub fn chassis_tag(code: u32) -> Option<&'static str> {
    Some(match code {
        3 | 4 | 6 | 7 | 15 | 16 | 24 => "desktop",
        5 => "pizzaBox",
        8..=10 | 14 => "laptop",
        11 => "handheld",
        13 => "allInOne",
        17 | 23 | 25 | 28 | 29 => "server",
        30 => "tablet",
        31 | 32 => "convertible",
        34 => "embedded",
        35 | 36 => "miniPc",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_values_serialize_with_kind_and_value() {
        let json = serde_json::to_value(HardwareDetail::bytes(DetailKey::Size, 512)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"key": "size", "value": {"kind": "bytes", "value": 512}})
        );
        let json = serde_json::to_value(HardwareDetail::tag(DetailKey::Media, "ssd")).unwrap();
        assert_eq!(
            json["value"],
            serde_json::json!({"kind": "tag", "value": "ssd"})
        );
    }

    #[test]
    fn chassis_tags() {
        assert_eq!(chassis_tag(3), Some("desktop"));
        assert_eq!(chassis_tag(10), Some("laptop"));
        assert_eq!(chassis_tag(2), None);
    }
}
