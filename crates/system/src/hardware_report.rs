//! Full hardware listing (dialog „Hardware auslesen“).
//!
//! Reads sysfs, procfs and the hwdata ID databases without privileges. Serial
//! numbers, UUIDs, MAC addresses and asset tags are never read: only the
//! attributes named below are opened, so nothing else can end up in the model.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use cachyos_center_core::hardware::{
    CacheInfo, CpuDetails, DetailKey, HardwareCategory, HardwareDetail, HardwareDevice,
    HardwareReport, MachineInfo, MemoryDetails, chassis_tag,
};

use crate::hardware::{cpu_info_from, memory_from};

/// Locations of the sources; [`Roots::system`] for the real system, a temporary
/// directory in tests.
#[derive(Debug, Clone)]
pub struct Roots {
    pub sys: PathBuf,
    pub proc: PathBuf,
    pub hwdata: PathBuf,
}

impl Roots {
    pub fn system() -> Self {
        Self {
            sys: PathBuf::from("/sys"),
            proc: PathBuf::from("/proc"),
            hwdata: PathBuf::from("/usr/share/hwdata"),
        }
    }
}

/// Reads one sysfs attribute, trimmed; `None` when missing, unreadable or empty.
fn attr(dir: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(name)).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Hex ID attribute (`0x10de` → `10de`).
fn hex_attr(dir: &Path, name: &str) -> Option<String> {
    attr(dir, name).map(|v| v.trim_start_matches("0x").to_ascii_lowercase())
}

fn link_name(path: &Path) -> Option<String> {
    std::fs::read_link(path)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|it| it.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    list.sort();
    list
}

/// Vendor strings that only say "not filled in".
fn placeholder(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    v.is_empty()
        || v.contains("to be filled")
        || v.contains("o.e.m.")
        || v.starts_with("default string")
        || v.starts_with("not specified")
        || v.starts_with("not applicable")
        || v == "none"
        || v == "system product name"
        || v == "system version"
        || v == "system manufacturer"
        || v == "base board"
        || v == "type1productconfigid"
        || v.chars().all(|c| c == '0' || c == '.' || c == ' ')
}

fn dmi(dir: &Path, name: &str) -> Option<String> {
    attr(dir, name).filter(|v| !placeholder(v))
}

// ---- ID databases ----------------------------------------------------------------

/// Names from `pci.ids`, parsed once for all devices.
#[derive(Debug, Default)]
pub struct PciIds {
    vendors: HashMap<String, String>,
    devices: HashMap<(String, String), String>,
    subsystems: HashMap<(String, String, String, String), String>,
    classes: HashMap<String, String>,
    subclasses: HashMap<(String, String), String>,
}

impl PciIds {
    pub fn parse(text: &str) -> Self {
        let mut ids = Self::default();
        let mut vendor: Option<String> = None;
        let mut device: Option<String> = None;
        let mut class: Option<String> = None;
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let tabs = line.bytes().take_while(|b| *b == b'\t').count();
            let rest = &line[tabs..];
            if tabs == 0 {
                device = None;
                if let Some(c) = rest.strip_prefix("C ") {
                    vendor = None;
                    let (id, name) = c.split_once("  ").unwrap_or((c, ""));
                    let id = id.trim().to_ascii_lowercase();
                    ids.classes.insert(id.clone(), name.trim().to_string());
                    class = Some(id);
                } else {
                    class = None;
                    let (id, name) = rest.split_once("  ").unwrap_or((rest, ""));
                    let id = id.trim().to_ascii_lowercase();
                    // Only 4-digit vendor lines; other top-level sections (e.g. "X") are skipped.
                    if id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                        ids.vendors.insert(id.clone(), name.trim().to_string());
                        vendor = Some(id);
                    } else {
                        vendor = None;
                    }
                }
                continue;
            }
            if let Some(c) = &class {
                if tabs == 1 {
                    let (id, name) = rest.split_once("  ").unwrap_or((rest, ""));
                    ids.subclasses.insert(
                        (c.clone(), id.trim().to_ascii_lowercase()),
                        name.trim().to_string(),
                    );
                }
                continue;
            }
            let Some(v) = &vendor else { continue };
            if tabs == 1 {
                let (id, name) = rest.split_once("  ").unwrap_or((rest, ""));
                let id = id.trim().to_ascii_lowercase();
                ids.devices
                    .insert((v.clone(), id.clone()), name.trim().to_string());
                device = Some(id);
            } else if tabs == 2
                && let Some(d) = &device
            {
                // "\t\tsvvv sddd  Name"
                let (pair, name) = rest.split_once("  ").unwrap_or((rest, ""));
                if let Some((sv, sd)) = pair.trim().split_once(' ') {
                    ids.subsystems.insert(
                        (
                            v.clone(),
                            d.clone(),
                            sv.to_ascii_lowercase(),
                            sd.to_ascii_lowercase(),
                        ),
                        name.trim().to_string(),
                    );
                }
            }
        }
        ids
    }

    pub fn vendor(&self, v: &str) -> Option<&str> {
        self.vendors.get(v).map(String::as_str)
    }

    pub fn device(&self, v: &str, d: &str) -> Option<&str> {
        self.devices
            .get(&(v.to_string(), d.to_string()))
            .map(String::as_str)
    }

    pub fn subsystem(&self, v: &str, d: &str, sv: &str, sd: &str) -> Option<&str> {
        self.subsystems
            .get(&(v.to_string(), d.to_string(), sv.to_string(), sd.to_string()))
            .map(String::as_str)
    }

    /// Name of the subclass, otherwise of the class.
    pub fn class(&self, class: &str, subclass: &str) -> Option<&str> {
        self.subclasses
            .get(&(class.to_string(), subclass.to_string()))
            .or_else(|| self.classes.get(class))
            .map(String::as_str)
    }
}

/// Vendor and product names from `usb.ids`.
#[derive(Debug, Default)]
pub struct UsbIds {
    vendors: HashMap<String, String>,
    products: HashMap<(String, String), String>,
}

impl UsbIds {
    pub fn parse(text: &str) -> Self {
        let mut ids = Self::default();
        let mut vendor: Option<String> = None;
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if !line.starts_with('\t') {
                let (id, name) = line.split_once("  ").unwrap_or((line, ""));
                let id = id.trim().to_ascii_lowercase();
                if id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    ids.vendors.insert(id.clone(), name.trim().to_string());
                    vendor = Some(id);
                } else {
                    // Class, language and HID tables follow the vendors.
                    vendor = None;
                }
            } else if !line.starts_with("\t\t")
                && let Some(v) = &vendor
            {
                let rest = line.trim_start();
                let (id, name) = rest.split_once("  ").unwrap_or((rest, ""));
                ids.products.insert(
                    (v.clone(), id.trim().to_ascii_lowercase()),
                    name.trim().to_string(),
                );
            }
        }
        ids
    }

    pub fn vendor(&self, v: &str) -> Option<&str> {
        self.vendors.get(v).map(String::as_str)
    }

    pub fn product(&self, v: &str, p: &str) -> Option<&str> {
        self.products
            .get(&(v.to_string(), p.to_string()))
            .map(String::as_str)
    }
}

/// Manufacturer names of the three-letter EDID codes (`pnp.ids`, tab separated).
pub fn pnp_names(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(id, name)| (id.trim().to_string(), name.trim().to_string()))
        .collect()
}

// ---- Machine and CPU ---------------------------------------------------------------

pub fn machine_from(dmi_dir: &Path) -> MachineInfo {
    MachineInfo {
        system_vendor: dmi(dmi_dir, "sys_vendor"),
        system_product: dmi(dmi_dir, "product_name"),
        system_version: dmi(dmi_dir, "product_version"),
        board_vendor: dmi(dmi_dir, "board_vendor"),
        board_name: dmi(dmi_dir, "board_name"),
        board_version: dmi(dmi_dir, "board_version"),
        firmware_vendor: dmi(dmi_dir, "bios_vendor"),
        firmware_version: dmi(dmi_dir, "bios_version"),
        firmware_date: dmi(dmi_dir, "bios_date"),
        chassis: attr(dmi_dir, "chassis_type")
            .and_then(|c| c.parse::<u32>().ok())
            .and_then(chassis_tag)
            .map(str::to_string),
    }
}

fn first_value<T: std::str::FromStr>(cpuinfo: &str, key: &str) -> Option<T> {
    cpuinfo.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == key).then(|| v.trim().parse().ok()).flatten()
    })
}

/// Size attribute of a cache (`32K`, `32768K`, `1M`).
fn cache_size(text: &str) -> Option<u64> {
    let t = text.trim();
    let (num, mult) = match t.chars().last()? {
        'K' => (&t[..t.len() - 1], 1024),
        'M' => (&t[..t.len() - 1], 1024 * 1024),
        'G' => (&t[..t.len() - 1], 1024 * 1024 * 1024),
        _ => (t, 1),
    };
    num.parse::<u64>().ok().and_then(|n| n.checked_mul(mult))
}

/// Number of CPUs in a list like `0,8` or `0-15`.
fn cpu_list_len(list: &str) -> u32 {
    list.trim()
        .split(',')
        .filter(|p| !p.is_empty())
        .map(|part| match part.split_once('-') {
            Some((a, b)) => match (a.parse::<u32>(), b.parse::<u32>()) {
                (Ok(a), Ok(b)) if b >= a => (b - a).saturating_add(1),
                _ => 1,
            },
            None => 1,
        })
        .sum()
}

pub fn cpu_from(cpuinfo: &str, cpu0: &Path) -> CpuDetails {
    let base = cpu_info_from(cpuinfo);
    let sockets = cpuinfo
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == "physical id").then(|| v.trim().to_string())
        })
        .collect::<BTreeSet<_>>()
        .len();
    let flags: String = first_value(cpuinfo, "flags").unwrap_or_default();
    let has = |f: &str| flags.split_whitespace().any(|x| x == f);
    let virtualization = if has("vmx") {
        Some("VT-x".to_string())
    } else if has("svm") {
        Some("AMD-V".to_string())
    } else {
        None
    };
    let khz = |name: &str| {
        attr(&cpu0.join("cpufreq"), name)
            .and_then(|v| v.parse::<u64>().ok())
            .and_then(|k| u32::try_from(k / 1000).ok())
    };
    let mut caches = Vec::new();
    for dir in sorted_entries(&cpu0.join("cache")) {
        let is_index = dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("index"));
        if !is_index {
            continue;
        }
        let (Some(level), Some(kind), Some(size)) = (
            attr(&dir, "level").and_then(|l| l.parse::<u8>().ok()),
            attr(&dir, "type"),
            attr(&dir, "size").and_then(|s| cache_size(&s)),
        ) else {
            continue;
        };
        caches.push(CacheInfo {
            level,
            kind,
            size_bytes: size,
            shared_by: attr(&dir, "shared_cpu_list")
                .map(|l| cpu_list_len(&l))
                .unwrap_or(1),
        });
    }
    CpuDetails {
        model: base.model,
        vendor: base.vendor,
        family: first_value(cpuinfo, "cpu family"),
        model_number: first_value(cpuinfo, "model"),
        stepping: first_value(cpuinfo, "stepping"),
        microcode: first_value(cpuinfo, "microcode"),
        sockets: u32::try_from(sockets.max(1)).unwrap_or(1),
        cores: base.cores,
        threads: base.threads,
        max_mhz: khz("cpuinfo_max_freq"),
        min_mhz: khz("cpuinfo_min_freq"),
        caches,
        isa_level: base.isa_level,
        virtualization,
    }
}

// ---- Network interfaces (attached to PCI/USB devices) --------------------------------

#[derive(Debug, Clone)]
struct NetIface {
    name: String,
    device: PathBuf,
    wireless: bool,
    speed_mbit: Option<u32>,
    state: Option<String>,
    /// PCI or USB device the interface belongs to, see [`assign_owners`].
    owner: Option<PathBuf>,
}

fn net_ifaces(net: &Path) -> Vec<NetIface> {
    let mut out = Vec::new();
    for dir in sorted_entries(net) {
        // Virtual interfaces (bridges, veth, VPN, loopback) have no device link.
        let Ok(device) = std::fs::canonicalize(dir.join("device")) else {
            continue;
        };
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let state = attr(&dir, "operstate");
        let speed_mbit = (state.as_deref() == Some("up"))
            .then(|| attr(&dir, "speed").and_then(|s| s.parse::<i64>().ok()))
            .flatten()
            .filter(|s| *s > 0)
            .and_then(|s| u32::try_from(s).ok());
        out.push(NetIface {
            name,
            wireless: dir.join("wireless").exists() || dir.join("phy80211").exists(),
            device,
            speed_mbit,
            state,
            owner: None,
        });
    }
    out
}

/// Interface names derived from the MAC address (`enx…`, `wlx…`) are shortened
/// to their prefix so the address never reaches the report.
fn iface_name(name: &str) -> String {
    match name.get(..3) {
        Some(prefix @ ("enx" | "wlx"))
            if name.len() == 15 && name[3..].bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            format!("{prefix}…")
        }
        _ => name.to_string(),
    }
}

/// Assigns every interface to the nearest PCI or USB device above it (or the
/// device itself). PCI functions own their interface directly, USB adapters via
/// their interface directory (`1-4:1.0`), virtio-net and Broadcom WLAN via a
/// sub-bus (`virtio0`, `bcma0:1`). Only the device and its direct parent are
/// considered, so bridges above a network card never match.
fn assign_owners(ifaces: &mut [NetIface], devices: &BTreeSet<PathBuf>) {
    for iface in ifaces {
        iface.owner = iface
            .device
            .ancestors()
            // The device itself or its direct parent; deeper interfaces (Thunderbolt
            // host-to-host below the controller) belong to no listed device.
            .take(2)
            .find(|p| devices.contains(*p))
            .map(Path::to_path_buf);
    }
}

/// Canonical paths of the PCI devices and USB devices (no interfaces, no root hubs).
fn bus_devices(roots: &Roots) -> BTreeSet<PathBuf> {
    let pci = sorted_entries(&roots.sys.join("bus/pci/devices"));
    let usb = sorted_entries(&roots.sys.join("bus/usb/devices"))
        .into_iter()
        .filter(|d| {
            d.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.contains(':') && !n.starts_with("usb"))
        });
    pci.into_iter()
        .chain(usb)
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .collect()
}

fn attach_ifaces(device: &mut HardwareDevice, path: &Path, ifaces: &[NetIface]) {
    let own = |i: &&NetIface| i.owner.as_deref() == Some(path);
    for iface in ifaces.iter().filter(own) {
        device.category = HardwareCategory::Network;
        device.details.push(HardwareDetail::text(
            DetailKey::Interface,
            iface_name(&iface.name),
        ));
        device.details.push(HardwareDetail::tag(
            DetailKey::Connection,
            if iface.wireless { "wifi" } else { "ethernet" },
        ));
        if let Some(s) = iface.speed_mbit {
            device.details.push(HardwareDetail::text(
                DetailKey::Speed,
                format!("{s} Mbit/s"),
            ));
        }
        if let Some(state) = &iface.state {
            device
                .details
                .push(HardwareDetail::tag(DetailKey::State, state.clone()));
        }
    }
}

// ---- PCI ---------------------------------------------------------------------------

/// Driver version of the proprietary or open NVIDIA module (`/proc/driver/nvidia/version`).
pub fn nvidia_version(text: &str) -> Option<String> {
    let line = text.lines().next()?;
    line.split_whitespace()
        .find(|w| {
            w.contains('.')
                && w.split('.').count() >= 2
                && w.split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_string)
}

fn pci_devices(
    roots: &Roots,
    ids: &PciIds,
    ifaces: &[NetIface],
    nvidia: Option<&str>,
) -> Vec<HardwareDevice> {
    let mut out = Vec::new();
    for dir in sorted_entries(&roots.sys.join("bus/pci/devices")) {
        let (Some(vendor), Some(device)) = (hex_attr(&dir, "vendor"), hex_attr(&dir, "device"))
        else {
            continue;
        };
        let class = hex_attr(&dir, "class").unwrap_or_default();
        let (class_id, subclass_id) = (
            class.get(0..2).unwrap_or("").to_string(),
            class.get(2..4).unwrap_or("").to_string(),
        );
        let address = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let driver = link_name(&dir.join("driver"));
        let category = if class_id == "03" {
            HardwareCategory::Gpu
        } else {
            HardwareCategory::Pci
        };
        let mut details = Vec::new();
        if let Some(name) = ids.class(&class_id, &subclass_id) {
            details.push(HardwareDetail::text(DetailKey::Class, name));
        }
        if let (Some(sv), Some(sd)) = (
            hex_attr(&dir, "subsystem_vendor"),
            hex_attr(&dir, "subsystem_device"),
        ) && sv != "0000"
        {
            let name = ids
                .subsystem(&vendor, &device, &sv, &sd)
                .map(str::to_string)
                .or_else(|| ids.vendor(&sv).map(str::to_string));
            if let Some(name) = name {
                details.push(HardwareDetail::text(DetailKey::Subsystem, name));
            }
        }
        if let Some(rev) = hex_attr(&dir, "revision") {
            details.push(HardwareDetail::text(DetailKey::Revision, rev));
        }
        if let (Some(speed), Some(width)) = (
            attr(&dir, "current_link_speed"),
            attr(&dir, "current_link_width"),
        ) && width != "0"
            && !speed.starts_with("Unknown")
        {
            details.push(HardwareDetail::text(
                DetailKey::PciLink,
                format!("x{width} · {speed}"),
            ));
        }
        if category == HardwareCategory::Gpu {
            if let Some(vram) = attr(&dir, "mem_info_vram_total").and_then(|v| v.parse().ok()) {
                details.push(HardwareDetail::bytes(DetailKey::Vram, vram));
            }
            if driver.as_deref() == Some("nvidia")
                && let Some(v) = nvidia
            {
                details.push(HardwareDetail::text(DetailKey::DriverVersion, v));
            }
        }
        let mut item = HardwareDevice {
            category,
            name: ids
                .device(&vendor, &device)
                .map(str::to_string)
                .unwrap_or_else(|| format!("Device {device}")),
            vendor: ids.vendor(&vendor).map(str::to_string),
            driver,
            ids: Some(format!("pci {vendor}:{device}")),
            location: Some(format!("PCI {address}")),
            details,
        };
        if let Ok(path) = std::fs::canonicalize(&dir) {
            attach_ifaces(&mut item, &path, ifaces);
        }
        out.push(item);
    }
    out
}

// ---- USB ---------------------------------------------------------------------------

fn usb_devices(roots: &Roots, ids: &UsbIds, ifaces: &[NetIface]) -> Vec<HardwareDevice> {
    let mut out = Vec::new();
    for dir in sorted_entries(&roots.sys.join("bus/usb/devices")) {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Interfaces (`1-4:1.0`) are not devices; root hubs (`usb1`) are the controllers.
        if name.contains(':') || name.starts_with("usb") {
            continue;
        }
        let (Some(vendor), Some(product)) =
            (hex_attr(&dir, "idVendor"), hex_attr(&dir, "idProduct"))
        else {
            continue;
        };
        let mut details = Vec::new();
        if let Some(v) = attr(&dir, "version") {
            details.push(HardwareDetail::text(DetailKey::UsbVersion, v));
        }
        if let Some(speed) = attr(&dir, "speed") {
            details.push(HardwareDetail::text(
                DetailKey::Speed,
                format!("{speed} Mbit/s"),
            ));
        }
        // Driver of the first interface with one (usbhid, snd-usb-audio, btusb, …).
        let driver = sorted_entries(&dir)
            .into_iter()
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(&format!("{name}:")))
            })
            .find_map(|p| link_name(&p.join("driver")));
        let mut item = HardwareDevice {
            category: HardwareCategory::Usb,
            name: attr(&dir, "product")
                .or_else(|| ids.product(&vendor, &product).map(str::to_string))
                .unwrap_or_else(|| format!("Device {product}")),
            vendor: attr(&dir, "manufacturer")
                .filter(|m| !placeholder(m))
                .or_else(|| ids.vendor(&vendor).map(str::to_string)),
            driver,
            ids: Some(format!("usb {vendor}:{product}")),
            location: Some(format!("USB {name}")),
            details,
        };
        if let Ok(path) = std::fs::canonicalize(&dir) {
            attach_ifaces(&mut item, &path, ifaces);
        }
        out.push(item);
    }
    out
}

// ---- Block devices -----------------------------------------------------------------

fn storage(roots: &Roots) -> Vec<HardwareDevice> {
    let mut out = Vec::new();
    for dir in sorted_entries(&roots.sys.join("block")) {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // loop, zram, dm-* and other virtual devices have no `device`.
        let device = dir.join("device");
        if !device.exists() {
            continue;
        }
        let path = std::fs::canonicalize(&device).unwrap_or_default();
        let path_text = path.to_string_lossy();
        let transport = if name.starts_with("nvme") {
            "nvme"
        } else if path_text.contains("/usb") {
            "usb"
        } else if name.starts_with("mmcblk") {
            "mmc"
        } else if path_text.contains("/ata") {
            "sata"
        } else if name.starts_with("vd") {
            "virtio"
        } else {
            "other"
        };
        let mut details = Vec::new();
        if let Some(sectors) = attr(&dir, "size").and_then(|s| s.parse::<u64>().ok()) {
            details.push(HardwareDetail::bytes(
                DetailKey::Size,
                sectors.saturating_mul(512),
            ));
        }
        details.push(HardwareDetail::tag(DetailKey::Transport, transport));
        if let Some(rot) = attr(&dir.join("queue"), "rotational") {
            details.push(HardwareDetail::tag(
                DetailKey::Media,
                if rot == "1" { "hdd" } else { "ssd" },
            ));
        }
        if let Some(rem) = attr(&dir, "removable") {
            details.push(HardwareDetail::flag(DetailKey::Removable, rem == "1"));
        }
        let firmware = attr(&device, "firmware_rev").or_else(|| attr(&device, "rev"));
        if let Some(fw) = firmware {
            details.push(HardwareDetail::text(DetailKey::Firmware, fw));
        }
        // NVMe namespaces: the driver sits on the controller (`device` = nvme0).
        let driver =
            link_name(&device.join("driver")).or_else(|| link_name(&device.join("device/driver")));
        out.push(HardwareDevice {
            category: HardwareCategory::Storage,
            name: attr(&device, "model").unwrap_or_else(|| name.clone()),
            vendor: attr(&device, "vendor").filter(|v| !placeholder(v) && v != "ATA"),
            driver,
            ids: None,
            location: Some(name),
            details,
        });
    }
    out
}

// ---- Displays (EDID) ---------------------------------------------------------------

/// Data from an EDID base block. The serial number fields are not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edid {
    pub manufacturer: String,
    pub product_code: u16,
    pub name: Option<String>,
    pub year: Option<u16>,
    pub width_cm: u8,
    pub height_cm: u8,
    pub preferred: Option<(u32, u32, u32)>,
}

pub fn parse_edid(raw: &[u8]) -> Option<Edid> {
    const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if raw.len() < 128 || raw[..8] != HEADER {
        return None;
    }
    let m = u16::from_be_bytes([raw[8], raw[9]]);
    let letter = |shift: u16| char::from(b'A' - 1 + u8::try_from((m >> shift) & 0x1f).unwrap_or(0));
    let manufacturer: String = [letter(10), letter(5), letter(0)].iter().collect();
    let product_code = u16::from_le_bytes([raw[10], raw[11]]);
    // Some panels write garbage (255 → 2245); only plausible years are kept.
    let year = Some(1990 + u16::from(raw[17])).filter(|y| raw[17] != 0 && *y <= 2100);
    let mut name = None;
    let mut preferred = None;
    for i in 0..4 {
        let d = &raw[54 + i * 18..72 + i * 18];
        let clock = u32::from(u16::from_le_bytes([d[0], d[1]]));
        if clock != 0 {
            if preferred.is_none() {
                let h_active = u32::from(d[2]) | (u32::from(d[4] & 0xf0) << 4);
                let h_blank = u32::from(d[3]) | (u32::from(d[4] & 0x0f) << 8);
                let v_active = u32::from(d[5]) | (u32::from(d[7] & 0xf0) << 4);
                let v_blank = u32::from(d[6]) | (u32::from(d[7] & 0x0f) << 8);
                let total = (h_active + h_blank) * (v_active + v_blank);
                let hz = if total > 0 {
                    // Pixel clock in units of 10 kHz.
                    ((u64::from(clock) * 10_000 + u64::from(total) / 2) / u64::from(total)) as u32
                } else {
                    0
                };
                preferred = Some((h_active, v_active, hz));
            }
        } else if d[3] == 0xfc {
            // Monitor name; 0xff (serial number) is deliberately skipped.
            let text: String = d[5..18]
                .iter()
                .take_while(|b| **b != 0x0a && **b != 0)
                .filter(|b| b.is_ascii_graphic() || **b == b' ')
                .map(|b| char::from(*b))
                .collect();
            let text = text.trim().to_string();
            if !text.is_empty() {
                name = Some(text);
            }
        }
    }
    Some(Edid {
        manufacturer,
        product_code,
        name,
        year,
        width_cm: raw[21],
        height_cm: raw[22],
        preferred,
    })
}

fn displays(roots: &Roots, pnp: &HashMap<String, String>) -> Vec<HardwareDevice> {
    let mut out = Vec::new();
    for dir in sorted_entries(&roots.sys.join("class/drm")) {
        let file = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Connectors are named `cardN-<connector>`.
        let Some((_, connector)) = file.split_once('-') else {
            continue;
        };
        if attr(&dir, "status").as_deref() != Some("connected") {
            continue;
        }
        let Some(edid) = std::fs::read(dir.join("edid"))
            .ok()
            .and_then(|raw| parse_edid(&raw))
        else {
            continue;
        };
        let mut details = Vec::new();
        // The preferred mode from the EDID, not necessarily the mode in use.
        if let Some((w, h, hz)) = edid.preferred {
            let mode = if hz > 0 {
                format!("{w} × {h} @ {hz} Hz")
            } else {
                format!("{w} × {h}")
            };
            details.push(HardwareDetail::text(DetailKey::PreferredMode, mode));
        }
        if edid.width_cm > 0 && edid.height_cm > 0 {
            let diag = (f64::from(edid.width_cm).powi(2) + f64::from(edid.height_cm).powi(2))
                .sqrt()
                / 2.54;
            details.push(HardwareDetail::text(
                DetailKey::ScreenSize,
                format!("{} × {} cm (≈ {diag:.0}″)", edid.width_cm, edid.height_cm),
            ));
        }
        if let Some(year) = edid.year {
            details.push(HardwareDetail::text(
                DetailKey::ManufactureYear,
                year.to_string(),
            ));
        }
        out.push(HardwareDevice {
            category: HardwareCategory::Display,
            name: edid
                .name
                .clone()
                .unwrap_or_else(|| format!("{} {:04X}", edid.manufacturer, edid.product_code)),
            vendor: Some(
                pnp.get(&edid.manufacturer)
                    .cloned()
                    .unwrap_or_else(|| edid.manufacturer.clone()),
            ),
            driver: None,
            ids: Some(format!(
                "edid {}{:04X}",
                edid.manufacturer, edid.product_code
            )),
            location: Some(connector.to_string()),
            details,
        });
    }
    out
}

// ---- Audio (ALSA cards) --------------------------------------------------------------

pub fn audio_from(cards: &str) -> Vec<HardwareDevice> {
    let mut out = Vec::new();
    let mut lines = cards.lines().peekable();
    while let Some(line) = lines.next() {
        // " 0 [NVidia         ]: HDA-Intel - HDA NVidia"
        let Some((head, rest)) = line.split_once("]: ") else {
            continue;
        };
        let index = head.split_whitespace().next().unwrap_or("").to_string();
        let (driver, name) = rest.split_once(" - ").unwrap_or((rest, rest));
        let second = lines
            .next_if(|l| l.starts_with("  "))
            .map(|l| l.trim().to_string())
            .unwrap_or_default();
        let usb = second.contains(" at usb-");
        out.push(HardwareDevice {
            category: HardwareCategory::Audio,
            name: name.trim().to_string(),
            vendor: None,
            driver: Some(driver.trim().to_string()),
            ids: None,
            location: Some(format!("ALSA card {index}")),
            details: vec![HardwareDetail::tag(
                DetailKey::Connection,
                if usb { "usb" } else { "pci" },
            )],
        });
    }
    out
}

// ---- Input devices -----------------------------------------------------------------

fn input_bus(code: &str) -> &'static str {
    match code {
        "0003" => "usb",
        "0005" => "bluetooth",
        "0011" => "ps2",
        "0018" => "i2c",
        "0019" => "host",
        "0006" => "virtual",
        _ => "other",
    }
}

/// One physical input device, merged from its input nodes.
struct InputEntry {
    /// `(bus, vendor, product)`, or `(bus, name, "")` without IDs.
    key: (String, String, String),
    name: String,
    kinds: BTreeSet<&'static str>,
    bus: String,
    vendor: String,
    product: String,
}

pub fn input_from(devices: &str) -> Vec<HardwareDevice> {
    let mut merged: Vec<InputEntry> = Vec::new();
    for block in devices.split("\n\n") {
        let mut name = None;
        let mut bus = "0000".to_string();
        let mut vendor = "0000".to_string();
        let mut product = "0000".to_string();
        let mut kinds = BTreeSet::new();
        for line in block.lines() {
            if let Some(n) = line.strip_prefix("N: Name=") {
                name = Some(n.trim().trim_matches('"').to_string());
            } else if let Some(i) = line.strip_prefix("I: ") {
                for part in i.split_whitespace() {
                    match part.split_once('=') {
                        Some(("Bus", v)) => bus = v.to_ascii_lowercase(),
                        Some(("Vendor", v)) => vendor = v.to_ascii_lowercase(),
                        Some(("Product", v)) => product = v.to_ascii_lowercase(),
                        _ => {}
                    }
                }
            } else if let Some(h) = line.strip_prefix("H: Handlers=") {
                for handler in h.split_whitespace() {
                    if handler == "kbd" {
                        kinds.insert("keyboard");
                    } else if handler.starts_with("mouse") {
                        kinds.insert("mouse");
                    } else if handler.starts_with("js") {
                        kinds.insert("joystick");
                    }
                }
            }
            // `U:` (unique id, e.g. a Bluetooth address) and `P:` are not read.
        }
        let Some(name) = name else { continue };
        // Jack detection and speaker beeps register as "input" without a real bus.
        if !matches!(
            input_bus(&bus),
            "usb" | "bluetooth" | "ps2" | "i2c" | "host"
        ) {
            continue;
        }
        // One physical device often registers several input nodes (mouse plus its
        // keyboard functions): merge them by bus IDs, or by name without IDs.
        let key = if vendor == "0000" {
            (bus.clone(), name.clone(), String::new())
        } else {
            (bus.clone(), vendor.clone(), product.clone())
        };
        match merged.iter_mut().find(|e| e.key == key) {
            Some(entry) => {
                if name.len() < entry.name.len() {
                    entry.name = name;
                }
                entry.kinds.extend(kinds);
            }
            None => merged.push(InputEntry {
                key,
                name,
                kinds,
                bus,
                vendor,
                product,
            }),
        }
    }
    merged
        .into_iter()
        .map(
            |InputEntry {
                 name,
                 kinds,
                 bus,
                 vendor,
                 product,
                 ..
             }| {
                let mut details = vec![HardwareDetail::tag(DetailKey::Connection, input_bus(&bus))];
                if !kinds.is_empty() {
                    details.push(HardwareDetail::tag(
                        DetailKey::InputKind,
                        kinds.into_iter().collect::<Vec<_>>().join(","),
                    ));
                }
                HardwareDevice {
                    category: HardwareCategory::Input,
                    name,
                    vendor: None,
                    driver: None,
                    ids: (vendor != "0000").then(|| format!("{vendor}:{product}")),
                    location: None,
                    details,
                }
            },
        )
        .collect()
}

// ---- Power supplies and batteries ----------------------------------------------------

/// Name of a power supply when it is a plain kernel name (`BAT0`, `AC`, `ADP1`).
/// Peripherals are named after their identity (`hid-<MAC>-battery`,
/// `ps-controller-battery-<MAC>`, `hid-<serial>-battery`); those are dropped.
fn has_hex_run(text: &str, len: usize) -> bool {
    text.as_bytes()
        .split(|b| !b.is_ascii_hexdigit())
        .any(|run| run.len() >= len)
}

fn supply_id(id: &str) -> Option<String> {
    (!id.is_empty()
        && id.len() <= 12
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !id.starts_with("hid-")
        && !id.contains("battery")
        && !has_hex_run(id, 6))
    .then(|| id.to_string())
}

fn power(roots: &Roots) -> Vec<HardwareDevice> {
    let mut out = Vec::new();
    for dir in sorted_entries(&roots.sys.join("class/power_supply")) {
        let id = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kind = attr(&dir, "type").unwrap_or_default();
        let safe_id = supply_id(&id);
        let mut details = Vec::new();
        if let Some(scope) = attr(&dir, "scope") {
            details.push(HardwareDetail::tag(
                DetailKey::Scope,
                scope.to_ascii_lowercase(),
            ));
        }
        if let Some(status) = attr(&dir, "status") {
            details.push(HardwareDetail::tag(
                DetailKey::Status,
                status.to_ascii_lowercase(),
            ));
        }
        if let Some(c) = attr(&dir, "capacity") {
            details.push(HardwareDetail::text(DetailKey::Capacity, format!("{c} %")));
        }
        let full = attr(&dir, "energy_full").or_else(|| attr(&dir, "charge_full"));
        let design = attr(&dir, "energy_full_design").or_else(|| attr(&dir, "charge_full_design"));
        if let (Some(full), Some(design)) = (
            full.and_then(|v| v.parse::<f64>().ok()),
            design.and_then(|v| v.parse::<f64>().ok()),
        ) && design > 0.0
        {
            details.push(HardwareDetail::text(
                DetailKey::Health,
                format!("{:.0} %", full / design * 100.0),
            ));
        }
        if let Some(t) = attr(&dir, "technology").filter(|t| t != "Unknown") {
            details.push(HardwareDetail::text(DetailKey::Technology, t));
        }
        if let Some(c) = attr(&dir, "cycle_count").filter(|c| c != "0") {
            details.push(HardwareDetail::text(DetailKey::Cycles, c));
        }
        out.push(HardwareDevice {
            category: HardwareCategory::Power,
            name: attr(&dir, "model_name").unwrap_or_else(|| {
                let name = [kind.as_str(), safe_id.as_deref().unwrap_or("")]
                    .iter()
                    .filter(|p| !p.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ");
                if name.is_empty() {
                    "Power supply".to_string()
                } else {
                    name
                }
            }),
            vendor: attr(&dir, "manufacturer").filter(|m| !placeholder(m)),
            driver: None,
            ids: None,
            location: safe_id,
            details,
        });
    }
    out
}

// ---- Everything --------------------------------------------------------------------

/// Collects the full report below `roots`.
pub fn collect_from(roots: &Roots) -> HardwareReport {
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let pci_ids = PciIds::parse(&read(roots.hwdata.join("pci.ids")));
    let usb_ids = UsbIds::parse(&read(roots.hwdata.join("usb.ids")));
    let pnp = pnp_names(&read(roots.hwdata.join("pnp.ids")));
    let nvidia = nvidia_version(&read(roots.proc.join("driver/nvidia/version")));
    let mut ifaces = net_ifaces(&roots.sys.join("class/net"));
    assign_owners(&mut ifaces, &bus_devices(roots));
    let memory = memory_from(&read(roots.proc.join("meminfo")));

    let mut devices = Vec::new();
    devices.extend(pci_devices(roots, &pci_ids, &ifaces, nvidia.as_deref()));
    devices.extend(usb_devices(roots, &usb_ids, &ifaces));
    devices.extend(storage(roots));
    devices.extend(displays(roots, &pnp));
    devices.extend(audio_from(&read(roots.proc.join("asound/cards"))));
    devices.extend(input_from(&read(roots.proc.join("bus/input/devices"))));
    devices.extend(power(roots));
    // Stable order: by category, then as read.
    let mut grouped: BTreeMap<HardwareCategory, Vec<HardwareDevice>> = BTreeMap::new();
    for d in devices {
        grouped.entry(d.category).or_default().push(d);
    }

    HardwareReport {
        machine: machine_from(&roots.sys.join("class/dmi/id")),
        cpu: cpu_from(
            &read(roots.proc.join("cpuinfo")),
            &roots.sys.join("devices/system/cpu/cpu0"),
        ),
        memory: MemoryDetails {
            total_bytes: memory.total_bytes,
            swap_total_bytes: memory.swap_total_bytes,
        },
        devices: grouped.into_values().flatten().collect(),
        collected_at: cachyos_center_core::now(),
    }
}

pub fn collect() -> HardwareReport {
    collect_from(&Roots::system())
}
