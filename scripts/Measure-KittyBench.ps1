# Aggregate one or more complete `ttb bench` logs per build (nearest-rank p50/p95).
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string[]]$Baseline,
    [string[]]$Candidate = @(),
    [ValidateRange(0,119)][int]$Warmup = 2
)
$ErrorActionPreference = 'Stop'
$culture = [Globalization.CultureInfo]::InvariantCulture

function Read-Batch([string[]]$Paths) {
    $signature = $null
    $batchApcs = $null
    $samples = [System.Collections.Generic.List[object]]::new()
    foreach ($path in $Paths) {
        $ready = $null; $done = $false; $frame = 0; $geometry = '-'
        foreach ($line in (Get-Content -LiteralPath $path)) {
            if ($line -like 'error:*') { throw "Failed run ${path}: $line" }
            if ($line -like 'READY *') {
                if ($null -ne $ready) { throw "Multiple runs in ${path}; use one file per run" }
                $ready = ConvertFrom-StringData ($line.Substring(6).Replace(' ',"`n"))
                if ($ready.mode -notin 'encode','rex' -or $ready.pixels -notmatch '^\d+x\d+$' -or
                    $ready.raw -notmatch '^[1-9]\d*$' -or $ready.frames -notmatch '^[1-9]\d*$' -or
                    $ready.interval_ms -notmatch '^\d+$' -or $ready.expected_keys -ne '0' -or
                    $ready.repair_resize -ne 'false') {
                    throw "Not a supported speed run: $path (no key injection or resize repair)"
                }
                # Logs from before the batching experiment were always one APC per write.
                $batch = if ($ready.ContainsKey('batch_apcs')) { $ready.batch_apcs } else { '1' }
                if ($batch -notmatch '^([1-9]|1[0-6])$' -or ($ready.mode -eq 'encode' -and $batch -ne '1')) {
                    throw "Invalid APC batch size: $path"
                }
                if ($null -ne $batchApcs -and $batch -ne $batchApcs) { throw "APC batch size differs within a comparison group: $path" }
                $batchApcs = $batch
                if ([int]$ready.frames -le $Warmup) { throw "No samples after warmup: $path" }
                $metrics = if ($ready.mode -eq 'encode') { 'encode_ms','wire','chunks' } else {
                    'write_ms','send_ms','ack_ms','wire','chunks','write_calls'
                }
            } elseif ($line -like 'frame=*') {
                $frame++
                $row = ConvertFrom-StringData ($line.Replace(' ',"`n"))
                if ($null -eq $ready -or $done -or $row.frame -ne "$frame" -or $frame -gt [int]$ready.frames) {
                    throw "Unexpected frame order: $path"
                }
                if ($ready.mode -eq 'rex') {
                    if ($row.coherent -ne 'true' -or $row.grid -notmatch '^\d+x\d+$' -or
                        $row.cell -notmatch '^\d+x\d+$' -or $row.area -notmatch '^\d+x\d+$') {
                        throw "Frame $frame has unstable geometry: $path"
                    }
                    $current = "$($row.grid)/$($row.cell)/$($row.area)"
                    if ($frame -gt 1 -and $current -ne $geometry) { throw "Geometry changed: $path" }
                    $geometry = $current
                }
                $sample = @{}
                foreach ($metric in $metrics) {
                    $pattern = if ($metric.EndsWith('_ms')) { '^\d+(\.\d+)?$' } else { '^[1-9]\d*$' }
                    if ($row[$metric] -notmatch $pattern) { throw "Missing or invalid $metric at frame ${frame}: $path" }
                    $sample[$metric] = [double]::Parse($row[$metric], $culture)
                }
                if ($frame -gt $Warmup) { $samples.Add($sample) }
            } elseif ($line -match '^summary n=(\d+) ') {
                if ($null -eq $ready -or $done -or $Matches[1] -ne $ready.frames -or $frame -ne [int]$ready.frames) {
                    throw "Unexpected summary: $path"
                }
                $done = $true
            }
        }
        if (!$done) { throw "Incomplete run: $path" }
        $key = "$($ready.mode) $($ready.pixels) $($ready.raw) $($ready.frames) $($ready.interval_ms) $geometry"
        if ($null -ne $signature -and $key -ne $signature) { throw "Run conditions differ: $path" }
        $signature = $key
    }
    return [pscustomobject]@{
        Signature=$signature; Mode=$ready.mode; Pixels=$ready.pixels; Geometry=$geometry
        Runs=$Paths.Count; Metrics=$metrics; Samples=$samples; BatchApcs=[int]$batchApcs
    }
}

function Quantile($Batch, [string]$Metric, [double]$Q) {
    $sorted = @($Batch.Samples | ForEach-Object { $_[$Metric] } | Sort-Object)
    return $sorted[[int][math]::Ceiling($sorted.Count * $Q) - 1]
}

$base = Read-Batch $Baseline
$next = if ($Candidate.Count) { Read-Batch $Candidate }
$nextBatch = if ($null -ne $next) { $next.BatchApcs }
if ($null -ne $next -and ($base.Signature -ne $next.Signature -or $base.Runs -ne $next.Runs)) {
    throw 'Baseline and candidate require matching modes, sizes, pane geometries, intervals, frame counts and run counts'
}
foreach ($metric in $base.Metrics) {
    foreach ($pct in 50,95) {
        $a = Quantile $base $metric ($pct / 100)
        $b = if ($null -ne $next) { Quantile $next $metric ($pct / 100) }
        $change = if ($null -ne $b -and $a -ne 0) { [math]::Round(100 * ($b - $a) / $a, 2) }
        [pscustomobject][ordered]@{
            mode = $base.Mode; pixels = $base.Pixels; metric = $metric; percentile = "p$pct"
            baseline = $a; candidate = $b
            change_pct = $change
            samples_per_build = $base.Samples.Count; runs_per_build = $base.Runs
            geometry = $base.Geometry; warmup_per_run = $Warmup
            baseline_batch_apcs = $base.BatchApcs; candidate_batch_apcs = $nextBatch
        }
    }
}
