# Offline tests for the benchmark report; times are deliberately synthetic.
$ErrorActionPreference = 'Stop'
$measure = Join-Path $PSScriptRoot '../scripts/Measure-KittyBench.ps1'
$dir = Join-Path ([IO.Path]::GetTempPath()) ('ttb-bench-test-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null

function Write-Fixture($Name, [int[]]$Times, [int]$Batch = 0, [switch]$Rex, [switch]$Resize, [switch]$Incomplete) {
    $path = Join-Path $dir $Name
    $mode = if ($Rex) { 'rex' } else { 'encode' }
    $lines = @("READY pixels=32x32 raw=4096 frames=$($Times.Count) interval_ms=0 expected_keys=0 mode=$mode repair_resize=false")
    if ($Batch -gt 0) { $lines[0] += " batch_apcs=$Batch" }
    for ($i = 0; $i -lt $Times.Count; $i++) {
        $line = "frame=$($i + 1) chunks=2 wire=5500"
        $time = $Times[$i]
        if ($Rex) {
            $coherent = if ($Resize -and $i -eq 0) { 'false' } else { 'true' }
            $lines += "$line write_calls=1 write_ms=1.5 send_ms=2.0 ack_ms=$time grid=80x24 cell=8x16 area=640x384 coherent=$coherent"
        } else {
            $lines += "$line encode_ms=$time"
        }
    }
    if (!$Incomplete) { $lines += "summary n=$($Times.Count) ${mode}_p50_ms=1.0" }
    Set-Content -LiteralPath $path -Value $lines -Encoding Ascii
    return $path
}

function Expect-Error([scriptblock]$Action, [string]$Pattern) {
    try { & $Action | Out-Null } catch {
        if ($_.Exception.Message -like "*$Pattern*") { return }
        throw
    }
    throw "Expected error: $Pattern"
}

try {
    $a1 = Write-Fixture 'a1.log' @(999, 7, 3)
    $a2 = Write-Fixture 'a2.log' @(999, 5, 9)
    $b1 = Write-Fixture 'b1.log' @(999, 2, 1)
    $b2 = Write-Fixture 'b2.log' @(999, 4, 3)
    $rows = @(& $measure -Baseline @($a1,$a2) -Candidate @($b1,$b2) -Warmup 1)
    $p50 = $rows | Where-Object { $_.metric -eq 'encode_ms' -and $_.percentile -eq 'p50' }
    $p95 = $rows | Where-Object { $_.metric -eq 'encode_ms' -and $_.percentile -eq 'p95' }
    if ($rows.Count -ne 6 -or $p50.baseline -ne 5 -or $p50.candidate -ne 2 -or
        $p50.change_pct -ne -60 -or $p95.baseline -ne 9 -or $p95.candidate -ne 4 -or
        $p50.samples_per_build -ne 4 -or $p50.runs_per_build -ne 2) { throw 'Incorrect pooled statistics' }

    $rex = Write-Fixture 'rex.log' @(4, 5, 6) -Rex
    $writes = @(& $measure -Baseline $rex | Where-Object { $_.metric -eq 'write_calls' })
    if ($writes.Count -ne 2 -or $writes[0].baseline -ne 1 -or $null -ne $writes[0].candidate) {
        throw 'Incorrect standalone Rex statistics'
    }
    $rex4 = Write-Fixture 'rex4.log' @(4, 5, 6) -Rex -Batch 4
    $comparison = @(& $measure -Baseline $rex -Candidate $rex4)
    if ($comparison[0].baseline_batch_apcs -ne 1 -or $comparison[0].candidate_batch_apcs -ne 4) {
        throw 'Incorrect batch metadata in comparison'
    }
    Expect-Error { & $measure -Baseline @($rex,$rex4) } 'batch size differs'
    $resize = Write-Fixture 'resize.log' @(4, 5, 6) -Rex -Resize
    $incomplete = Write-Fixture 'incomplete.log' @(4, 5, 6) -Incomplete
    Expect-Error { & $measure -Baseline $resize } 'unstable geometry'
    Expect-Error { & $measure -Baseline $incomplete } 'Incomplete run'
    Expect-Error { & $measure -Baseline $a1 -Candidate $rex } 'matching modes'
    Expect-Error { & $measure -Baseline $a1 -Warmup 3 } 'No samples after warmup'
} finally {
    Remove-Item -LiteralPath $dir -Recurse -Force
}
