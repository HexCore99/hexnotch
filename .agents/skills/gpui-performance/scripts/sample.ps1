# Emit one object per interval. CPU is measured in percent of one logical core.
param(
    [Parameter(Mandatory)][ValidateRange(1,2147483647)][int]$ProcessId,
    [ValidateRange(1,3600)][int]$Seconds = 60
)
$ErrorActionPreference = 'Stop'
$process = Get-Process -Id $ProcessId
try {
    $previous = $process.TotalProcessorTime.TotalSeconds
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $last = 0.0
    for ($i = 0; $i -lt $Seconds; $i++) {
        Start-Sleep -Seconds 1
        $process.Refresh()
        if ($process.HasExited) { throw "Process $ProcessId exited during sampling" }
        $cpu = $process.TotalProcessorTime.TotalSeconds
        $now = $timer.Elapsed.TotalSeconds
        [pscustomobject]@{
            ProcessId = $ProcessId
            ElapsedSec = [math]::Round($now, 3)
            IntervalSec = [math]::Round($now - $last, 3)
            CpuCorePct = [math]::Round(100 * ($cpu - $previous) / ($now - $last), 3)
            PrivateMiB = [math]::Round($process.PrivateMemorySize64 / 1MB, 2)
            WorkingSetMiB = [math]::Round($process.WorkingSet64 / 1MB, 2)
            Handles = $process.HandleCount
            Threads = $process.Threads.Count
        }
        $last = $now
        $previous = $cpu
    }
} finally {
    $process.Dispose()
}
