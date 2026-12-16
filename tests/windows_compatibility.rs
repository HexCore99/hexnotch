#[test]
fn distribution_targets_windows_10_22h2() {
    let setup = include_str!("../packaging/wi-notch.iss");
    let manifest =
        roxmltree::Document::parse(include_str!("../packaging/AppxManifest.xml")).unwrap();
    let desktop = manifest
        .descendants()
        .find(|node| node.attribute("Name") == Some("Windows.Desktop"))
        .unwrap();
    assert_eq!(desktop.attribute("MinVersion"), Some("10.0.19045.0"));
    assert!(setup.lines().any(|line| line == "MinVersion=10.0.19045"));
    assert!(
        setup
            .lines()
            .any(|line| line == "ArchitecturesAllowed=x64compatible")
    );
}
