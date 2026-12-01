//! Opt-in tests against official packages. Set `VSYNTH_ZIP` and/or
//! `VSYNTH_XT_ZIP` to the paths of the V-Synth and V-Synth XT update packages.

use vsynth_pkg::Model;

#[test]
fn real_package_loads() {
    let Some(path) = std::env::var_os("VSYNTH_ZIP") else {
        println!("skipping real_package_loads: VSYNTH_ZIP is not set");
        return;
    };
    let package = vsynth_pkg::load(path).expect("official package should load");
    assert_eq!(package.model, Model::VSynth);
    assert_eq!(package.known_build, Some("V-Synth OS 2.00"));
    assert_eq!(package.flash.len(), 0x40_0000);
    assert_eq!(package.disk.len(), 32_768_000);
    assert_eq!(package.os_version.as_deref(), Some("2.00"));
    assert_eq!(&package.disk[510..512], &[0x55, 0xAA]);
}

#[test]
fn real_xt_package_loads() {
    let Some(path) = std::env::var_os("VSYNTH_XT_ZIP") else {
        println!("skipping real_xt_package_loads: VSYNTH_XT_ZIP is not set");
        return;
    };
    let package = vsynth_pkg::load(path).expect("official XT package should load");
    assert_eq!(package.model, Model::VSynthXt);
    assert_eq!(package.known_build, Some("V-Synth XT OS 2.02"));
    assert_eq!(package.flash.len(), 0x80_0000);
    assert_eq!(package.disk.len(), 65_536_000);
    assert_eq!(package.os_version.as_deref(), Some("2.02"));
}
