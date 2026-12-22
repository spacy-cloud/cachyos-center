#![allow(clippy::unwrap_used)]
//! QA-Runde 2: Regressionen der Netzwerk-Zuordnung und der Akku-Namen nach 6960f13.

use std::path::Path;

use cachyos_center_core::hardware::{DetailKey, DetailValue, HardwareCategory, HardwareDevice};
use cachyos_center_system::hardware_report::{Roots, collect_from};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link(target: &Path, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, at).unwrap();
}

fn roots(root: &Path) -> Roots {
    Roots {
        sys: root.join("sys"),
        proc: root.join("proc"),
        hwdata: root.join("hwdata"),
    }
}

fn pci(r: &Roots, path: &str, vendor: &str, device: &str, class: &str) -> std::path::PathBuf {
    let dir = r.sys.join("devices").join(path);
    write(&dir.join("vendor"), &format!("0x{vendor}\n"));
    write(&dir.join("device"), &format!("0x{device}\n"));
    write(&dir.join("class"), &format!("0x{class}\n"));
    let addr = dir.file_name().unwrap().to_owned();
    link(&dir, &r.sys.join("bus/pci/devices").join(addr));
    dir
}

fn usb(r: &Roots, path: &str, vendor: &str, product: &str) -> std::path::PathBuf {
    let dir = r.sys.join("devices").join(path);
    write(&dir.join("idVendor"), &format!("{vendor}\n"));
    write(&dir.join("idProduct"), &format!("{product}\n"));
    let name = dir.file_name().unwrap().to_owned();
    link(&dir, &r.sys.join("bus/usb/devices").join(name));
    dir
}

fn netdev(r: &Roots, name: &str, device: &Path) {
    std::fs::create_dir_all(device).unwrap();
    let net = r.sys.join("class/net").join(name);
    link(device, &net.join("device"));
    write(&net.join("operstate"), "up\n");
}

fn network_ids(devices: &[HardwareDevice]) -> Vec<String> {
    devices
        .iter()
        .filter(|d| d.category == HardwareCategory::Network)
        .map(|d| d.ids.clone().unwrap_or_default())
        .collect()
}

fn iface(d: &HardwareDevice) -> Option<String> {
    d.details.iter().find_map(|x| match (&x.key, &x.value) {
        (DetailKey::Interface, DetailValue::Text(t)) => Some(t.clone()),
        _ => None,
    })
}

/// USB-Netzwerkadapter hinter zwei verschachtelten Hubs.
#[test]
fn qa2_usb_nic_behind_nested_hubs() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    let xhci = pci(&r, "pci0000:00/0000:00:14.0", "8086", "a36d", "0c0330");
    let _ = xhci;
    let base = "pci0000:00/0000:00:14.0/usb2";
    usb(&r, &format!("{base}/2-1"), "05e3", "0626");
    usb(&r, &format!("{base}/2-1/2-1.3"), "05e3", "0626");
    let nic = usb(&r, &format!("{base}/2-1/2-1.3/2-1.3.2"), "0bda", "8156");
    netdev(&r, "eth7", &nic.join("2-1.3.2:1.0"));
    let report = collect_from(&r);
    assert_eq!(network_ids(&report.devices), vec!["usb 0bda:8156"]);
}

/// USB-Adapter mit Netz-Interface in Konfiguration 2 (cdc_ncm) und Interface-Nummer > 9.
#[test]
fn qa2_usb_nic_config2_interface10() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    let nic = usb(&r, "pci0000:00/0000:00:14.0/usb3/3-2", "0bda", "8153");
    netdev(&r, "enx001122334455", &nic.join("3-2:2.10"));
    let report = collect_from(&r);
    let d = report
        .devices
        .iter()
        .find(|d| d.ids.as_deref() == Some("usb 0bda:8153"))
        .unwrap();
    assert_eq!(d.category, HardwareCategory::Network);
    assert_eq!(iface(d).as_deref(), Some("enx…"));
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("001122334455"), "{json}");
}

/// Thunderbolt-Dock: PCIe-Tunnel mit Brücken, NIC als PCI-Funktion tief verschachtelt.
#[test]
fn qa2_thunderbolt_dock_pci_nic() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    pci(&r, "pci0000:00/0000:00:07.0", "8086", "9a23", "060400");
    pci(
        &r,
        "pci0000:00/0000:00:07.0/0000:20:00.0",
        "8086",
        "15ef",
        "060400",
    );
    pci(
        &r,
        "pci0000:00/0000:00:07.0/0000:20:00.0/0000:21:01.0",
        "8086",
        "15ef",
        "060400",
    );
    let nic = pci(
        &r,
        "pci0000:00/0000:00:07.0/0000:20:00.0/0000:21:01.0/0000:22:00.0",
        "8086",
        "15f3",
        "020000",
    );
    netdev(&r, "enp34s0", &nic);
    let report = collect_from(&r);
    assert_eq!(network_ids(&report.devices), vec!["pci 8086:15f3"]);
}

/// Thunderbolt-Netzwerk (thunderbolt-net, Host-zu-Host): kein PCI/USB-Gerät,
/// darf nichts falsch zuordnen.
#[test]
fn qa2_thunderbolt_net_xdomain() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    let nhi = pci(&r, "pci0000:00/0000:00:0d.2", "8086", "9a1b", "0c0340");
    netdev(&r, "thunderbolt0", &nhi.join("domain0/0-0/0-1/0-1.0"));
    let report = collect_from(&r);
    assert!(
        network_ids(&report.devices).is_empty(),
        "{:?}",
        network_ids(&report.devices)
    );
}

/// VM: virtio-net hängt als `virtio0` unter dem PCI-Gerät (vor 6960f13 zugeordnet).
#[test]
fn qa2_virtio_net_in_vm() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    let dev = pci(&r, "pci0000:00/0000:00:03.0", "1af4", "1041", "020000");
    netdev(&r, "enp0s3", &dev.join("virtio0"));
    let report = collect_from(&r);
    let d = report
        .devices
        .iter()
        .find(|d| d.ids.as_deref() == Some("pci 1af4:1041"))
        .unwrap();
    assert_eq!(iface(d).as_deref(), Some("enp0s3"), "{d:#?}");
}

/// Broadcom-WLAN auf dem bcma-Bus unter dem PCI-Gerät (b43/brcmsmac).
#[test]
fn qa2_bcma_wifi() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    let dev = pci(
        &r,
        "pci0000:00/0000:00:1c.1/0000:02:00.0",
        "14e4",
        "4365",
        "028000",
    );
    netdev(&r, "wlp2s0", &dev.join("bcma0:1"));
    let report = collect_from(&r);
    let d = report
        .devices
        .iter()
        .find(|d| d.ids.as_deref() == Some("pci 14e4:4365"))
        .unwrap();
    assert_eq!(iface(d).as_deref(), Some("wlp2s0"), "{d:#?}");
}

/// Akkus: harmlose Namen bleiben, Peripherie ohne Kennung, nie leerer Name.
#[test]
fn qa2_power_supply_names() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    let ps = r.sys.join("class/power_supply");
    write(&ps.join("BAT0/type"), "Battery\n");
    write(&ps.join("AC/type"), "Mains\n");
    write(&ps.join("ADP1/type"), "Mains\n");
    write(&ps.join("hidpp_battery_0/type"), "Battery\n");
    write(&ps.join("hidpp_battery_0/model_name"), "G502 X\n");
    write(
        &ps.join("sony_controller_battery_a1:b2:c3:d4:e5:f6/type"),
        "Battery\n",
    );
    write(
        &ps.join("nintendo_switch_controller_battery_a1b2c3d4e5f6/type"),
        "Battery\n",
    );
    write(
        &ps.join("steam-controller-SN12345678-battery/type"),
        "Battery\n",
    );
    write(&ps.join("ucsi-source-psy-USBC000:001/type"), "USB\n");
    // Ohne type und ohne model_name, Name wird verworfen.
    std::fs::create_dir_all(ps.join("hid-a1:b2:c3:d4:e5:f6-battery")).unwrap();
    let report = collect_from(&r);
    let json = serde_json::to_string(&report).unwrap();
    for leak in ["a1:b2", "a1b2c3d4e5f6", "SN12345678"] {
        assert!(!json.contains(leak), "{leak} in {json}");
    }
    let names: Vec<_> = report
        .devices
        .iter()
        .map(|d| (d.name.clone(), d.location.clone()))
        .collect();
    assert!(
        names.contains(&("Battery BAT0".into(), Some("BAT0".into()))),
        "{names:?}"
    );
    assert!(names.contains(&("G502 X".into(), None)), "{names:?}");
    assert!(
        report.devices.iter().all(|d| !d.name.trim().is_empty()),
        "leerer Name: {names:?}"
    );
}

/// Hypothetisch: kurzer Name, der selbst eine Kennung ist (12 Hex-Ziffern ohne Trenner).
#[test]
fn qa2_power_supply_bare_hex_id() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    write(
        &r.sys.join("class/power_supply/a1b2c3d4e5f6/type"),
        "Battery\n",
    );
    let json = serde_json::to_string(&collect_from(&r)).unwrap();
    assert!(!json.contains("a1b2c3d4e5f6"), "{json}");
}
