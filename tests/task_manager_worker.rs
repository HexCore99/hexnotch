use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn worker_samples_resorts_and_exits_on_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wi-notch"))
        .arg("--task-manager-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Sample by CPU, re-sort that reading by memory, then sample again.
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&[1, 0, 0, 1, 1, 1])
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let mut lines = std::str::from_utf8(&output.stdout).unwrap().lines();
    assert_eq!(lines.next(), Some("ready"));
    let samples: Vec<serde_json::Value> = lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0]["reading"], 1);
    assert_eq!(samples[1]["reading"], 1);
    assert_eq!(samples[2]["reading"], 2);
    let rows = samples[1]["apps"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(
        rows.windows(2)
            .all(|pair| pair[0]["mem"].as_u64().unwrap() >= pair[1]["mem"].as_u64().unwrap())
    );
}
