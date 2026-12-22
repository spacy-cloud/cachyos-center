#![allow(clippy::unwrap_used)]
//! Full hardware listing against a fake sysfs/procfs.

use std::path::Path;

use cachyos_center_core::hardware::{DetailKey, DetailValue, HardwareCategory, HardwareDevice};
use cachyos_center_system::hardware_report::{
    PciIds, Roots, UsbIds, audio_from, collect_from, input_from, nvidia_version, parse_edid,
};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link(target: &Path, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, at).unwrap();
}

const PCI_IDS: &str = "\
# comment
10de  NVIDIA Corporation
\t2204  GA102 [GeForce RTX 3090]
\t\t1043 87b3  ROG Strix RTX 3090
10ec  Realtek Semiconductor Co., Ltd.
\t8125  RTL8125 2.5GbE Controller
1043  ASUSTeK Computer Inc.
C 02  Network controller
\t00  Ethernet controller
C 03  Display controller
\t00  VGA compatible controller
";

const USB_IDS: &str = "\
046d  Logitech, Inc.
\tc339  Pro Gaming Keyboard
C 03  Human Interface Device
";

/// 128-byte EDID: "DEL", product 0xA0B1, name "DELL U2723QE", 3840x2160@60, 60x34 cm, 2022.
fn edid() -> Vec<u8> {
    let mut e = vec![0u8; 128];
    e[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    // D=4, E=5, L=12 → 00100 00101 01100
    let m: u16 = (4 << 10) | (5 << 5) | 12;
    e[8..10].copy_from_slice(&m.to_be_bytes());
    e[10..12].copy_from_slice(&0xa0b1u16.to_le_bytes());
    // Serial number bytes: must never show up.
    e[12..16].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    e[17] = 32; // 2022
    e[21] = 60;
    e[22] = 34;
    // Detailed timing: 594 MHz, 3840+560 x 2160+90 → 60 Hz.
    let d = &mut e[54..72];
    d[0..2].copy_from_slice(&59400u16.to_le_bytes());
    d[2] = (3840 & 0xff) as u8;
    d[3] = (560 & 0xff) as u8;
    d[4] = (((3840 >> 8) as u8) << 4) | ((560 >> 8) as u8);
    d[5] = (2160 & 0xff) as u8;
    d[6] = 90;
    d[7] = ((2160 >> 8) as u8) << 4;
    // Name descriptor.
    let n = &mut e[72..90];
    n[3] = 0xfc;
    n[5..18].copy_from_slice(b"DELL U2723QE\n");
    // Serial descriptor: must be ignored.
    let s = &mut e[90..108];
    s[3] = 0xff;
    s[5..18].copy_from_slice(b"SECRET123456\n");
    e
}

fn fake_system(root: &Path) -> Roots {
    let sys = root.join("sys");
    let proc = root.join("proc");
    let hw = root.join("hwdata");
    write(&hw.join("pci.ids"), PCI_IDS);
    write(&hw.join("usb.ids"), USB_IDS);
    write(&hw.join("pnp.ids"), "DEL\tDell Inc.\n");

    // DMI with a vendor placeholder and serials that must not be read.
    let dmi = sys.join("class/dmi/id");
    write(&dmi.join("sys_vendor"), "ASUS\n");
    write(&dmi.join("product_name"), "System Product Name\n");
    write(&dmi.join("board_vendor"), "ASUSTeK COMPUTER INC.\n");
    write(&dmi.join("board_name"), "TUF GAMING B550M-PLUS\n");
    write(&dmi.join("board_version"), "Rev X.0x\n");
    write(&dmi.join("bios_vendor"), "American Megatrends Inc.\n");
    write(&dmi.join("bios_version"), "3636\n");
    write(&dmi.join("bios_date"), "01/04/2026\n");
    write(&dmi.join("chassis_type"), "3\n");
    write(&dmi.join("board_serial"), "SERIAL-BOARD\n");
    write(&dmi.join("product_uuid"), "UUID-SECRET\n");

    // CPU.
    write(
        &proc.join("cpuinfo"),
        "processor\t: 0\nvendor_id\t: AuthenticAMD\ncpu family\t: 25\nmodel\t\t: 33\nmodel name\t: AMD Ryzen 7 5700X 8-Core Processor\nstepping\t: 2\nmicrocode\t: 0xa201210\nphysical id\t: 0\ncore id\t\t: 0\nflags\t\t: fpu svm sse4_1\n\nprocessor\t: 1\nphysical id\t: 0\ncore id\t\t: 0\n",
    );
    let cpu0 = sys.join("devices/system/cpu/cpu0");
    write(&cpu0.join("cpufreq/cpuinfo_max_freq"), "4665835\n");
    write(&cpu0.join("cpufreq/cpuinfo_min_freq"), "550000\n");
    for (i, (level, kind, size, shared)) in [
        ("1", "Data", "32K", "0,8"),
        ("2", "Unified", "512K", "0,8"),
        ("3", "Unified", "32768K", "0-15"),
    ]
    .iter()
    .enumerate()
    {
        let d = cpu0.join(format!("cache/index{i}"));
        write(&d.join("level"), level);
        write(&d.join("type"), kind);
        write(&d.join("size"), size);
        write(&d.join("shared_cpu_list"), shared);
    }
    write(
        &proc.join("meminfo"),
        "MemTotal:       32768000 kB\nMemAvailable:   1000 kB\nSwapTotal:       1024 kB\nSwapFree: 1024 kB\n",
    );

    // PCI: GPU and network card with an interface.
    let devices = sys.join("devices/pci0000:00");
    let gpu = devices.join("0000:01:00.0");
    write(&gpu.join("vendor"), "0x10de\n");
    write(&gpu.join("device"), "0x2204\n");
    write(&gpu.join("class"), "0x030000\n");
    write(&gpu.join("subsystem_vendor"), "0x1043\n");
    write(&gpu.join("subsystem_device"), "0x87b3\n");
    write(&gpu.join("revision"), "0xa1\n");
    write(&gpu.join("current_link_speed"), "16.0 GT/s PCIe\n");
    write(&gpu.join("current_link_width"), "16\n");
    link(&sys.join("bus/pci/drivers/nvidia"), &gpu.join("driver"));
    let nic = devices.join("0000:07:00.0");
    write(&nic.join("vendor"), "0x10ec\n");
    write(&nic.join("device"), "0x8125\n");
    write(&nic.join("class"), "0x020000\n");
    link(&sys.join("bus/pci/drivers/r8169"), &nic.join("driver"));
    link(&gpu, &sys.join("bus/pci/devices/0000:01:00.0"));
    link(&nic, &sys.join("bus/pci/devices/0000:07:00.0"));
    let net = sys.join("class/net/lanhome");
    link(&nic, &net.join("device"));
    write(&net.join("operstate"), "up\n");
    write(&net.join("speed"), "1000\n");
    write(&net.join("address"), "aa:bb:cc:dd:ee:ff\n");
    // Virtual interface without a device: ignored.
    write(&sys.join("class/net/docker0/operstate"), "down\n");
    write(
        &proc.join("driver/nvidia/version"),
        "NVRM version: NVIDIA UNIX Open Kernel Module for x86_64  620.85.02  Release Build\n",
    );

    // USB keyboard plus a root hub that is skipped.
    let kb = sys.join("devices/usb/1-4");
    write(&kb.join("idVendor"), "046d\n");
    write(&kb.join("idProduct"), "c339\n");
    write(&kb.join("product"), "PRO Gaming Keyboard\n");
    write(&kb.join("manufacturer"), "Logitech\n");
    write(&kb.join("version"), " 2.00\n");
    write(&kb.join("speed"), "12\n");
    write(&kb.join("serial"), "KB-SERIAL\n");
    link(
        &sys.join("bus/usb/drivers/usbhid"),
        &kb.join("1-4:1.0/driver"),
    );
    link(&kb, &sys.join("bus/usb/devices/1-4"));
    let hub = sys.join("devices/usb/usb1");
    write(&hub.join("idVendor"), "1d6b\n");
    write(&hub.join("idProduct"), "0002\n");
    link(&hub, &sys.join("bus/usb/devices/usb1"));

    // NVMe disk and a loop device (ignored).
    let nvme_ctrl = sys.join("devices/nvme/nvme0");
    let ns = sys.join("block/nvme0n1");
    write(&ns.join("size"), "1953525168\n");
    write(&ns.join("removable"), "0\n");
    write(&ns.join("queue/rotational"), "0\n");
    write(&nvme_ctrl.join("model"), "Samsung SSD 980 PRO 1TB\n");
    write(&nvme_ctrl.join("firmware_rev"), "5B2QGXA7\n");
    write(&nvme_ctrl.join("serial"), "NVME-SERIAL\n");
    link(&nvme_ctrl, &ns.join("device"));
    write(&sys.join("block/loop0/size"), "8\n");

    // Display connector with EDID and one that is not connected.
    let conn = sys.join("class/drm/card1-DP-1");
    write(&conn.join("status"), "connected\n");
    std::fs::write(conn.join("edid"), edid()).unwrap();
    write(&sys.join("class/drm/card1-DP-3/status"), "disconnected\n");
    write(&sys.join("class/drm/card1/dev"), "226:1\n");

    // ALSA and input.
    write(
        &proc.join("asound/cards"),
        " 0 [NVidia         ]: HDA-Intel - HDA NVidia\n                      HDA NVidia at 0xfc080000 irq 114\n 3 [Headset        ]: USB-Audio - PRO X Wireless Gaming Headset\n                      Logitech PRO X Wireless Gaming Headset at usb-0000:0a:00.3-4, full speed\n",
    );
    write(
        &proc.join("bus/input/devices"),
        "I: Bus=0003 Vendor=046d Product=c339 Version=0111\nN: Name=\"Logitech PRO Gaming Keyboard\"\nP: Phys=usb-0000:0a:00.3-1/input0\nU: Uniq=AA:BB:CC:DD:EE:FF\nH: Handlers=sysrq kbd leds event2\n\nI: Bus=0003 Vendor=046d Product=c339 Version=0111\nN: Name=\"Logitech PRO Gaming Keyboard\"\nH: Handlers=kbd event3\n\nI: Bus=0019 Vendor=0000 Product=0001 Version=0000\nN: Name=\"Power Button\"\nH: Handlers=kbd event0\n",
    );

    // Peripheral battery.
    let bat = sys.join("class/power_supply/hidpp_battery_0");
    write(&bat.join("type"), "Battery\n");
    write(&bat.join("scope"), "Device\n");
    write(&bat.join("model_name"), "G502 LIGHTSPEED\n");
    write(&bat.join("manufacturer"), "Logitech\n");
    write(&bat.join("capacity"), "80\n");
    write(&bat.join("status"), "Discharging\n");
    write(&bat.join("serial_number"), "BAT-SERIAL\n");

    Roots {
        sys,
        proc,
        hwdata: hw,
    }
}

fn find<'a>(devices: &'a [HardwareDevice], name: &str) -> &'a HardwareDevice {
    devices
        .iter()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("{name} missing in {devices:#?}"))
}

fn detail(device: &HardwareDevice, key: DetailKey) -> Option<&DetailValue> {
    device
        .details
        .iter()
        .find(|d| d.key == key)
        .map(|d| &d.value)
}

fn text(v: &str) -> Option<&'static DetailValue> {
    Some(Box::leak(Box::new(DetailValue::Text(v.to_string()))))
}

fn tag(v: &str) -> Option<&'static DetailValue> {
    Some(Box::leak(Box::new(DetailValue::Tag(v.to_string()))))
}

#[test]
fn full_report_from_a_fake_system() {
    let dir = tempfile::tempdir().unwrap();
    let report = collect_from(&fake_system(dir.path()));

    // Machine: placeholder dropped, chassis translated.
    assert_eq!(report.machine.system_vendor.as_deref(), Some("ASUS"));
    assert_eq!(report.machine.system_product, None);
    assert_eq!(
        report.machine.board_name.as_deref(),
        Some("TUF GAMING B550M-PLUS")
    );
    assert_eq!(report.machine.firmware_version.as_deref(), Some("3636"));
    assert_eq!(report.machine.chassis.as_deref(), Some("desktop"));

    // CPU.
    let cpu = &report.cpu;
    assert_eq!(cpu.model, "AMD Ryzen 7 5700X 8-Core Processor");
    assert_eq!(
        (cpu.family, cpu.model_number, cpu.stepping),
        (Some(25), Some(33), Some(2))
    );
    assert_eq!(cpu.microcode.as_deref(), Some("0xa201210"));
    assert_eq!((cpu.sockets, cpu.cores, cpu.threads), (1, 1, 2));
    assert_eq!((cpu.max_mhz, cpu.min_mhz), (Some(4665), Some(550)));
    assert_eq!(cpu.virtualization.as_deref(), Some("AMD-V"));
    assert_eq!(cpu.caches.len(), 3);
    assert_eq!(cpu.caches[2].size_bytes, 32 * 1024 * 1024);
    assert_eq!(cpu.caches[2].shared_by, 16);
    assert_eq!(report.memory.total_bytes, 32_768_000 * 1024);

    let devices = &report.devices;
    // GPU with names, subsystem, link and NVIDIA driver version.
    let gpu = find(devices, "GA102 [GeForce RTX 3090]");
    assert_eq!(gpu.category, HardwareCategory::Gpu);
    assert_eq!(gpu.vendor.as_deref(), Some("NVIDIA Corporation"));
    assert_eq!(gpu.driver.as_deref(), Some("nvidia"));
    assert_eq!(gpu.ids.as_deref(), Some("pci 10de:2204"));
    assert_eq!(
        detail(gpu, DetailKey::Subsystem),
        text("ROG Strix RTX 3090")
    );
    assert_eq!(
        detail(gpu, DetailKey::PciLink),
        text("x16 · 16.0 GT/s PCIe")
    );
    assert_eq!(detail(gpu, DetailKey::DriverVersion), text("620.85.02"));
    assert_eq!(
        detail(gpu, DetailKey::Class),
        text("VGA compatible controller")
    );

    // PCI network card moved to "network" with its interface.
    let nic = find(devices, "RTL8125 2.5GbE Controller");
    assert_eq!(nic.category, HardwareCategory::Network);
    assert_eq!(detail(nic, DetailKey::Interface), text("lanhome"));
    assert_eq!(detail(nic, DetailKey::Connection), tag("ethernet"));
    assert_eq!(detail(nic, DetailKey::Speed), text("1000 Mbit/s"));

    // USB keyboard, root hub skipped.
    let kb = find(devices, "PRO Gaming Keyboard");
    assert_eq!(kb.category, HardwareCategory::Usb);
    assert_eq!(kb.vendor.as_deref(), Some("Logitech"));
    assert_eq!(kb.driver.as_deref(), Some("usbhid"));
    assert_eq!(detail(kb, DetailKey::UsbVersion), text("2.00"));
    assert!(
        !devices
            .iter()
            .any(|d| d.ids.as_deref() == Some("usb 1d6b:0002"))
    );

    // NVMe, loop skipped.
    let disk = find(devices, "Samsung SSD 980 PRO 1TB");
    assert_eq!(disk.category, HardwareCategory::Storage);
    assert_eq!(
        detail(disk, DetailKey::Size),
        Some(&DetailValue::Bytes(1_953_525_168 * 512))
    );
    assert_eq!(detail(disk, DetailKey::Transport), tag("nvme"));
    assert_eq!(detail(disk, DetailKey::Media), tag("ssd"));
    assert_eq!(detail(disk, DetailKey::Firmware), text("5B2QGXA7"));
    assert!(
        !devices
            .iter()
            .any(|d| d.location.as_deref() == Some("loop0"))
    );

    // Display from EDID.
    let display = find(devices, "DELL U2723QE");
    assert_eq!(display.category, HardwareCategory::Display);
    assert_eq!(display.vendor.as_deref(), Some("Dell Inc."));
    assert_eq!(display.location.as_deref(), Some("DP-1"));
    assert_eq!(
        detail(display, DetailKey::PreferredMode),
        text("3840 × 2160 @ 60 Hz")
    );
    assert_eq!(detail(display, DetailKey::ManufactureYear), text("2022"));

    // Audio, input (deduplicated), battery.
    assert_eq!(
        devices
            .iter()
            .filter(|d| d.category == HardwareCategory::Audio)
            .count(),
        2
    );
    assert_eq!(
        devices
            .iter()
            .filter(|d| d.name == "Logitech PRO Gaming Keyboard")
            .count(),
        1
    );
    let mouse_battery = find(devices, "G502 LIGHTSPEED");
    assert_eq!(mouse_battery.category, HardwareCategory::Power);
    assert_eq!(detail(mouse_battery, DetailKey::Capacity), text("80 %"));

    // Order: categories grouped as declared.
    let order: Vec<HardwareCategory> = devices.iter().map(|d| d.category).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);

    // Nothing private: no serial, UUID, MAC or unique id anywhere in the report.
    let json = serde_json::to_string(&report).unwrap();
    for secret in [
        "SERIAL",
        "UUID-SECRET",
        "SECRET123456",
        "aa:bb:cc",
        "AA:BB:CC",
        "BAT-SERIAL",
        "NVME-SERIAL",
        "KB-SERIAL",
        "docker0",
        "12345678",
    ] {
        assert!(!json.contains(secret), "{secret} leaked: {json}");
    }
}

#[test]
fn missing_sources_give_an_empty_report_instead_of_errors() {
    let dir = tempfile::tempdir().unwrap();
    let roots = Roots {
        sys: dir.path().join("sys"),
        proc: dir.path().join("proc"),
        hwdata: dir.path().join("hwdata"),
    };
    let report = collect_from(&roots);
    assert!(report.devices.is_empty());
    assert_eq!(report.machine.board_name, None);
    assert_eq!(report.cpu.threads, 0);
}

#[test]
fn edid_rejects_garbage_and_skips_the_serial() {
    assert!(parse_edid(&[0u8; 64]).is_none());
    assert!(parse_edid(&[0u8; 128]).is_none());
    let e = parse_edid(&edid()).unwrap();
    assert_eq!(e.manufacturer, "DEL");
    assert_eq!(e.product_code, 0xa0b1);
    assert_eq!(e.name.as_deref(), Some("DELL U2723QE"));
    assert_eq!(e.preferred, Some((3840, 2160, 60)));
    assert!(!format!("{e:?}").contains("SECRET"));
}

#[test]
fn id_databases() {
    let pci = PciIds::parse(PCI_IDS);
    assert_eq!(pci.device("10de", "2204"), Some("GA102 [GeForce RTX 3090]"));
    assert_eq!(
        pci.subsystem("10de", "2204", "1043", "87b3"),
        Some("ROG Strix RTX 3090")
    );
    assert_eq!(pci.class("02", "00"), Some("Ethernet controller"));
    assert_eq!(pci.class("02", "80"), Some("Network controller"));
    // A class line ends the vendor section.
    assert_eq!(pci.vendor("1043"), Some("ASUSTeK Computer Inc."));
    let usb = UsbIds::parse(USB_IDS);
    assert_eq!(usb.product("046d", "c339"), Some("Pro Gaming Keyboard"));
    assert_eq!(usb.vendor("046d"), Some("Logitech, Inc."));
}

#[test]
fn small_parsers() {
    assert_eq!(
        nvidia_version(
            "NVRM version: NVIDIA UNIX x86_64 Kernel Module  550.54.14  Thu Feb 22 01:44:30 UTC 2024"
        ),
        Some("550.54.14".to_string())
    );
    assert_eq!(nvidia_version(""), None);
    let audio = audio_from(
        " 2 [Camera         ]: USB-Audio - UGREEN Camera\n                      UGREEN Camera UGREEN Camera at usb-0000:0a:00.3-1, high speed\n",
    );
    assert_eq!(audio[0].name, "UGREEN Camera");
    assert_eq!(audio[0].driver.as_deref(), Some("USB-Audio"));
    assert_eq!(audio[0].details[0].value, DetailValue::Tag("usb".into()));
    let input = input_from(
        "I: Bus=0005 Vendor=046d Product=b034 Version=0003\nN: Name=\"MX Master 3S\"\nU: Uniq=11:22:33:44:55:66\nH: Handlers=mouse0 event7\n",
    );
    assert_eq!(input[0].name, "MX Master 3S");
    assert!(!format!("{input:?}").contains("11:22"));
}

#[test]
fn input_devices_are_merged_and_jacks_dropped() {
    let text = "I: Bus=0003 Vendor=046d Product=c08b Version=0111\nN: Name=\"Logitech G502 HERO Gaming Mouse\"\nH: Handlers=mouse0 event4\n\n\
I: Bus=0003 Vendor=046d Product=c08b Version=0111\nN: Name=\"Logitech G502 HERO Gaming Mouse Keyboard\"\nH: Handlers=kbd event5\n\n\
I: Bus=0000 Vendor=0000 Product=0000 Version=0000\nN: Name=\"HD-Audio Generic Front Mic\"\nH: Handlers=event9\n\n\
I: Bus=0010 Vendor=001f Product=0001 Version=0100\nN: Name=\"PC Speaker\"\nH: Handlers=kbd event10\n";
    let input = input_from(text);
    assert_eq!(input.len(), 1, "{input:#?}");
    assert_eq!(input[0].name, "Logitech G502 HERO Gaming Mouse");
    assert_eq!(
        input[0].details[1].value,
        DetailValue::Tag("keyboard,mouse".into())
    );
}

#[test]
fn implausible_edid_year_is_dropped() {
    let mut raw = edid();
    raw[17] = 255;
    assert_eq!(parse_edid(&raw).unwrap().year, None);
}
