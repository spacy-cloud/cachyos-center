#![allow(clippy::unwrap_used)]
//! QA-Tests (unabhängig) für den Hardware-Bericht: Datenschutz und Robustheit.

use std::path::Path;

use cachyos_center_system::hardware_report::{
    PciIds, Roots, UsbIds, audio_from, collect_from, input_from, nvidia_version, parse_edid,
    pnp_names,
};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link(target: &Path, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, at).unwrap();
}

fn empty_roots(root: &Path) -> Roots {
    Roots {
        sys: root.join("sys"),
        proc: root.join("proc"),
        hwdata: root.join("hwdata"),
    }
}

fn json(roots: &Roots) -> String {
    serde_json::to_string(&collect_from(roots)).unwrap()
}

// ---- Datenschutz ---------------------------------------------------------------

/// hid-input benennt Akkus `hid-<uniq>-battery`; uniq ist bei Bluetooth die MAC,
/// bei USB-HID die Seriennummer des Geräts.
#[test]
fn qa_hid_battery_name_does_not_leak_mac() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let bat = roots
        .sys
        .join("class/power_supply/hid-a1:b2:c3:d4:e5:f6-battery");
    write(&bat.join("type"), "Battery\n");
    write(&bat.join("scope"), "Device\n");
    write(&bat.join("model_name"), "MX Master 3S\n");
    write(&bat.join("capacity"), "55\n");
    let out = json(&roots);
    assert!(!out.contains("a1:b2:c3"), "MAC im Bericht: {out}");
}

/// hid-playstation: `ps-controller-battery-<MAC>`, ohne model_name.
#[test]
fn qa_ps_controller_battery_does_not_leak_mac() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let bat = roots
        .sys
        .join("class/power_supply/ps-controller-battery-a1:b2:c3:d4:e5:f6");
    write(&bat.join("type"), "Battery\n");
    write(&bat.join("scope"), "Device\n");
    write(&bat.join("capacity"), "90\n");
    let out = json(&roots);
    assert!(!out.contains("a1:b2:c3"), "MAC im Bericht: {out}");
}

/// USB-HID ohne Bluetooth: uniq = USB-Seriennummer.
#[test]
fn qa_usb_hid_battery_does_not_leak_serial() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let bat = roots
        .sys
        .join("class/power_supply/hid-SN0123456789ABCDEF-battery");
    write(&bat.join("type"), "Battery\n");
    write(&bat.join("model_name"), "Wireless Mouse\n");
    let out = json(&roots);
    assert!(
        !out.contains("SN0123456789"),
        "Seriennummer im Bericht: {out}"
    );
}

/// Schnittstellennamen nach MAC (`enx…`/`wlx…`, Policy `mac` bzw. 73-usb-net-by-mac).
#[test]
fn qa_mac_based_interface_name() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let usb = roots.sys.join("devices/usb/2-1");
    write(&usb.join("idVendor"), "0bda\n");
    write(&usb.join("idProduct"), "8153\n");
    link(&usb, &roots.sys.join("bus/usb/devices/2-1"));
    let iface = usb.join("2-1:1.0");
    std::fs::create_dir_all(&iface).unwrap();
    let net = roots.sys.join("class/net/enxa1b2c3d4e5f6");
    link(&iface, &net.join("device"));
    write(&net.join("operstate"), "up\n");
    let out = json(&roots);
    assert!(!out.contains("a1b2c3d4e5f6"), "MAC im Bericht: {out}");
}

/// Bösartige DMI-/USB-/Block-/EDID-Quellen: nur die Attribute, die nie gelesen
/// werden dürfen, enthalten Geheimnisse.
#[test]
fn qa_secret_attributes_never_read() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let dmi = roots.sys.join("class/dmi/id");
    for name in [
        "product_serial",
        "board_serial",
        "chassis_serial",
        "product_uuid",
        "board_asset_tag",
        "chassis_asset_tag",
        "product_sku",
    ] {
        write(&dmi.join(name), "QASECRET-DMI\n");
    }
    write(&dmi.join("sys_vendor"), "Vendor\n");
    // MMC mit cid/serial.
    let mmc = roots.sys.join("devices/mmc0/mmc0:0001");
    write(&mmc.join("serial"), "QASECRET-MMC\n");
    write(&mmc.join("cid"), "QASECRET-CID\n");
    write(&mmc.join("name"), "SD64G\n");
    let blk = roots.sys.join("block/mmcblk0");
    write(&blk.join("size"), "100\n");
    link(&mmc, &blk.join("device"));
    // SCSI/USB-Stick mit wwid und vpd.
    let sd = roots.sys.join("devices/usb/host0/target0:0:0/0:0:0:0");
    write(&sd.join("model"), "Flash Disk\n");
    write(&sd.join("wwid"), "QASECRET-WWID\n");
    write(&sd.join("vpd_pg80"), "QASECRET-VPD\n");
    let sdb = roots.sys.join("block/sda");
    write(&sdb.join("size"), "100\n");
    link(&sd, &sdb.join("device"));
    // Netz: address und perm_addr.
    let pci = roots.sys.join("devices/pci0000:00/0000:05:00.0");
    write(&pci.join("vendor"), "0x8086\n");
    write(&pci.join("device"), "0x2725\n");
    write(&pci.join("class"), "0x028000\n");
    link(&pci, &roots.sys.join("bus/pci/devices/0000:05:00.0"));
    let net = roots.sys.join("class/net/wlan0");
    link(&pci, &net.join("device"));
    write(&net.join("address"), "QASECRET-MAC\n");
    write(&net.join("perm_addr"), "QASECRET-PERM\n");
    std::fs::create_dir_all(net.join("wireless")).unwrap();
    // Input mit U: und P:.
    write(
        &roots.proc.join("bus/input/devices"),
        "I: Bus=0005 Vendor=046d Product=b034 Version=0003\nN: Name=\"MX\"\nP: Phys=QASECRET-PHYS\nS: Sysfs=/devices/QASECRET-SYSFS\nU: Uniq=QASECRET-UNIQ\nH: Handlers=mouse0 event7\n",
    );
    let out = json(&roots);
    assert!(!out.contains("QASECRET"), "Geheimnis im Bericht: {out}");
    assert!(out.contains("wlan0"));
}

/// EDID: Seriennummer im Basisblock, im 0xff-Deskriptor und in einem 0xfe-Text.
#[test]
fn qa_edid_serial_fields_and_week_not_in_report() {
    let mut e = vec![0u8; 256];
    e[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    e[8..10].copy_from_slice(&((4u16 << 10) | (5 << 5) | 12).to_be_bytes());
    e[12..16].copy_from_slice(&0xdead_beefu32.to_le_bytes());
    e[16] = 42;
    e[17] = 30;
    for (i, tag) in [0xffu8, 0xfe, 0xff, 0xfe].iter().enumerate() {
        let d = &mut e[54 + i * 18..72 + i * 18];
        d[3] = *tag;
        d[5..18].copy_from_slice(b"QAEDIDSERIAL\n");
    }
    // Erweiterungsblock mit Text.
    e[128..140].copy_from_slice(b"QAEDIDSERIAL");
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let conn = roots.sys.join("class/drm/card0-HDMI-A-1");
    write(&conn.join("status"), "connected\n");
    std::fs::write(conn.join("edid"), &e).unwrap();
    let out = json(&roots);
    assert!(out.contains("HDMI-A-1"), "{out}");
    assert!(!out.contains("QAEDID"), "{out}");
    assert!(!out.to_lowercase().contains("deadbeef"), "{out}");
    assert!(!out.contains("3735928559"), "{out}");
}

// ---- Robustheit ------------------------------------------------------------------

#[test]
fn qa_edid_fuzz_no_panic() {
    // Deterministischer Pseudo-Zufall, alle Längen 0..400.
    let mut x: u64 = 0x1234_5678;
    for len in 0..400usize {
        for round in 0..50 {
            let mut raw: Vec<u8> = (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x & 0xff) as u8
                })
                .collect();
            if len >= 8 && round % 2 == 0 {
                raw[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
            }
            let _ = parse_edid(&raw);
        }
    }
    // Extremwerte: alle Bits gesetzt, maximaler Takt, Blanking 0.
    let mut raw = vec![0xffu8; 128];
    raw[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    let e = parse_edid(&raw).unwrap();
    assert!(e.preferred.is_some());
    let mut raw = vec![0u8; 128];
    raw[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    raw[54] = 1; // Takt 1, total 0
    let e = parse_edid(&raw).unwrap();
    assert_eq!(e.preferred, Some((0, 0, 0)));
}

/// Name mit NUL-Bytes und Steuerzeichen statt 0x0a als Ende.
#[test]
fn qa_edid_name_with_nul_padding() {
    let mut raw = vec![0u8; 128];
    raw[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    raw[8..10].copy_from_slice(&((4u16 << 10) | (5 << 5) | 12).to_be_bytes());
    let d = &mut raw[54..72];
    d[3] = 0xfc;
    d[5..18].copy_from_slice(b"ABC\0\0\0\0\0\0\0\0\0\0");
    let e = parse_edid(&raw).unwrap();
    let name = e.name.unwrap_or_default();
    assert!(!name.contains('\0'), "NUL im Namen: {name:?}");
}

#[test]
fn qa_id_databases_garbage_no_panic() {
    let mut garbage = String::new();
    for i in 0..2000u32 {
        let tabs = "\t".repeat((i % 5) as usize);
        garbage.push_str(&format!(
            "{tabs}{:x}{}ä€\u{0}  name{}\n",
            i * 7919,
            if i % 3 == 0 { " " } else { "" },
            i
        ));
        if i % 97 == 0 {
            garbage.push_str("C \n\t\n\t\t\n C zz\nX 00  x\n\t\t \n");
        }
    }
    let huge_line = "a".repeat(1_000_000);
    let _ = PciIds::parse(&garbage);
    let _ = PciIds::parse(&huge_line);
    let _ = PciIds::parse("\t\t\t\t\t");
    let _ = PciIds::parse("C");
    let _ = UsbIds::parse(&garbage);
    let _ = UsbIds::parse(&huge_line);
    let _ = pnp_names(&garbage);
    let _ = pnp_names("\t\t\t");
}

#[test]
fn qa_proc_parsers_garbage_no_panic() {
    for text in [
        "",
        "\n\n\n",
        "]: ",
        " ]: - \n  at usb-",
        "N: Name=\nI: Bus=\nH: Handlers=",
        "I: Bus=0003 Vendor=0000 Product=0000\nN: Name=\"\"\n",
        "I: Bus=zzzz Vendor=äöü Product=€\nN: Name=\"ä\"",
        "NVRM version: . .. 1. .1 1..1",
    ] {
        let _ = audio_from(text);
        let _ = input_from(text);
        let _ = nvidia_version(text);
    }
    let big =
        "I: Bus=0003 Vendor=046d Product=c339\nN: Name=\"x\"\nH: Handlers=kbd\n\n".repeat(20_000);
    let out = input_from(&big);
    assert_eq!(out.len(), 1);
}

/// Kernelwerte am Rand des Wertebereichs: dürfen im Debug-Build nicht überlaufen.
#[test]
fn qa_extreme_sysfs_values_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let cpu0 = roots.sys.join("devices/system/cpu/cpu0");
    let idx = cpu0.join("cache/index0");
    write(&idx.join("level"), "1\n");
    write(&idx.join("type"), "Data\n");
    write(&idx.join("size"), "18446744073709551615K\n");
    write(&idx.join("shared_cpu_list"), "0-4294967295\n");
    write(&cpu0.join("cpufreq/cpuinfo_max_freq"), "-5\n");
    let blk = roots.sys.join("block/sdz");
    write(&blk.join("size"), "18446744073709551615\n");
    let dev = roots.sys.join("devices/fake/sdz");
    std::fs::create_dir_all(&dev).unwrap();
    link(&dev, &blk.join("device"));
    let ps = roots.sys.join("class/power_supply/BAT0");
    write(&ps.join("energy_full"), "NaN\n");
    write(&ps.join("energy_full_design"), "inf\n");
    write(
        &roots.proc.join("cpuinfo"),
        "processor : 0\ncpu family : 99999999999\n",
    );
    let result = std::panic::catch_unwind(|| collect_from(&roots));
    assert!(result.is_ok(), "collect_from panikt bei Extremwerten");
}

/// Ungültiges UTF-8 in Attributen und Dateinamen.
#[test]
fn qa_invalid_utf8_no_panic() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let usb = roots.sys.join("devices/usb/1-1");
    write(&usb.join("idVendor"), "046d\n");
    write(&usb.join("idProduct"), "c339\n");
    std::fs::write(usb.join("product"), [0xff, 0xfe, b'x']).unwrap();
    link(&usb, &roots.sys.join("bus/usb/devices/1-1"));
    let odd = roots
        .sys
        .join("class/power_supply")
        .join(std::ffi::OsStr::from_bytes(&[0xff, b'-', 0xfe]));
    write(&odd.join("type"), "Battery\n");
    std::fs::create_dir_all(roots.proc.join("x")).unwrap();
    std::fs::write(roots.proc.join("cpuinfo"), [0xc3, 0x28, b':', 0xa0]).unwrap();
    let r = collect_from(&roots);
    assert!(
        r.devices
            .iter()
            .any(|d| d.ids.as_deref() == Some("usb 046d:c339"))
    );
}

/// Symlink-Schleife in sysfs.
#[test]
fn qa_symlink_loop_no_hang() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let net = roots.sys.join("class/net/loop0");
    std::fs::create_dir_all(&net).unwrap();
    std::os::unix::fs::symlink(net.join("device"), net.join("device")).unwrap();
    let blk = roots.sys.join("block/sdq");
    std::fs::create_dir_all(&blk).unwrap();
    std::os::unix::fs::symlink(blk.join("device"), blk.join("device")).unwrap();
    let _ = collect_from(&roots);
}

/// Echtes System: nur ausgeben, nicht prüfen (manueller Vergleich mit lspci/lsusb/lsblk).
#[test]
#[ignore = "liest das echte System"]
fn qa_real_system_dump() {
    let report = cachyos_center_system::hardware_report::collect();
    let out = std::env::var("QA_DUMP").unwrap();
    std::fs::write(out, serde_json::to_string_pretty(&report).unwrap()).unwrap();
}

/// Echte PCIe-Topologie: Netzwerkkarte hängt hinter einer Brücke (verschachtelter sysfs-Pfad).
#[test]
fn qa_pci_bridge_above_nic_is_not_network() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    std::fs::create_dir_all(roots.hwdata.join("x")).unwrap();
    let bridge = roots
        .sys
        .join("devices/pci0000:00/0000:00:02.1/0000:03:09.0");
    write(&bridge.join("vendor"), "0x1022\n");
    write(&bridge.join("device"), "0x43ea\n");
    write(&bridge.join("class"), "0x060400\n");
    let nic = bridge.join("0000:07:00.0");
    write(&nic.join("vendor"), "0x10ec\n");
    write(&nic.join("device"), "0x8125\n");
    write(&nic.join("class"), "0x020000\n");
    link(&bridge, &roots.sys.join("bus/pci/devices/0000:03:09.0"));
    link(&nic, &roots.sys.join("bus/pci/devices/0000:07:00.0"));
    let net = roots.sys.join("class/net/eth0");
    link(&nic, &net.join("device"));
    write(&net.join("operstate"), "up\n");
    let report = collect_from(&roots);
    let network: Vec<_> = report
        .devices
        .iter()
        .filter(|d| d.category == cachyos_center_core::hardware::HardwareCategory::Network)
        .map(|d| d.ids.clone().unwrap_or_default())
        .collect();
    assert_eq!(network, vec!["pci 10ec:8125".to_string()], "{network:?}");
}

#[test]
fn qa_extreme_cache_size_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let idx = roots.sys.join("devices/system/cpu/cpu0/cache/index0");
    write(&idx.join("level"), "1\n");
    write(&idx.join("type"), "Data\n");
    write(&idx.join("size"), "18446744073709551615K\n");
    assert!(std::panic::catch_unwind(|| collect_from(&roots)).is_ok());
}

#[test]
fn qa_extreme_cpu_list_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let roots = empty_roots(dir.path());
    let idx = roots.sys.join("devices/system/cpu/cpu0/cache/index0");
    write(&idx.join("level"), "1\n");
    write(&idx.join("type"), "Data\n");
    write(&idx.join("size"), "32K\n");
    write(&idx.join("shared_cpu_list"), "0-4294967295\n");
    assert!(std::panic::catch_unwind(|| collect_from(&roots)).is_ok());
}
