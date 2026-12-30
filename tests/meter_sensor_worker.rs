use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn sensor_worker_returns_only_requested_readings_and_exits_on_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_HexNotch"))
        .arg("--meter-sensors")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // RAM and VRAM. VRAM may be unavailable on a headless machine.
    let mask = (1u16 << 6) | (1 << 7);
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&mask.to_le_bytes().repeat(2))
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let samples: Vec<[Option<f64>; 8]> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(samples.len(), 2);
    for sample in samples {
        assert!(sample[2].is_some_and(|ram| ram > 0.));
        assert_eq!(sample[..2], [None; 2]);
        assert_eq!(sample[4..], [None; 4]);
    }
}
