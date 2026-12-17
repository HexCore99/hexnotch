# Compare two runs

Build each revision with `cargo build --release --locked`. Record commit and dirty state, executable path, Windows build, GPU/driver, power mode, refresh rate, scaling and display layout. Hold profile, media state, search corpus and clipboard fixture constant. Identify the main PID separately from `--task-manager-worker`. Avoid opening the app's own Task Manager to measure idle.

```powershell
Get-Process -Name HexNotch | Select-Object Id,Path,StartTime
# Substitute the verified PID and a unique output path per trial.
& .agents/skills/gpui-performance/scripts/sample.ps1 -ProcessId 1234 -Seconds 90 |
    Export-Csv -NoTypeInformation -NoClobber -Path "$env:TEMP/hexnotch-base-idle-01.csv"
```

1. Wait for startup scans to settle. Try three paired trials per relevant state. Include quiet compact and collapsed idle, repeated hover reversals, page switching, and the affected feature active then closed. Run long enough to include periodic work. Keep screen recording off during measurements.
2. Compare CPU time per elapsed second (100% is one logical core), median and peak private bytes, resident working set, threads and handles. Include elapsed times and run-to-run spread. Sample child processes separately. Private bytes do not identify allocation sites or GPU residency.
3. For spikes use [Windows Performance Recorder and Analyzer](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/) with available CPU, GPU and power profiles. Align the interaction interval with sampled stacks, wakeups, per-process engine activity and compositor events. Check idle wake frequency and measured energy where supported. CPU alone cannot establish power savings.
4. For pacing capture app present timestamps via ETW or PresentMon. Compare median and p95 consecutive intervals and counts over the display period (1000 / Hz ms) during continuous motion only. Separate intentional holds, other windows and recorder drops. For growth compare heap traces or allocation stacks across identical cycles. State unavailable metrics and avoid attributing differences inside baseline noise.
