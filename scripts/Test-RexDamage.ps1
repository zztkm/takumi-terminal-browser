# Run inside the visible dedicated Rex console, with its Windows GUI PID.
# The observer is not part of the timed benchmark. Only ROI hashes leave memory.
param([Parameter(Mandatory)][int]$RexPid,
      [string]$NewResult,
      [ValidateSet('blink','input','scroll','idle','mixed')][string[]]$Cases=@('blink','input','scroll','idle','mixed'))
$ErrorActionPreference='Stop'
$exe=(Resolve-Path "$PSScriptRoot\..\target\release\kitty-probe.exe").Path
if($NewResult){New-Item -ItemType File -Path $NewResult -ErrorAction Stop | Out-Null}
$failed=$false
foreach($case in $Cases){
    $reference=@{}; $frames=if($case -eq 'mixed'){4}else{2}
    foreach($mode in 'full','dirty','auto'){
        $si=New-Object Diagnostics.ProcessStartInfo
        $si.FileName=$exe; $si.Arguments="compare --mode $mode --case $case --frames $frames --hold-ms 1800"
        $si.UseShellExecute=$false; $si.RedirectStandardError=$true
        $p=[Diagnostics.Process]::Start($si)
        $samples=@(); $columns=0; $rows=0
        try {
            while($true){
                $read=$p.StandardError.ReadLineAsync()
                if(!$read.Wait(15000)){throw 'Timeout waiting for compare'}
                $line=$read.Result; if($null -eq $line){break}
                if($line -match '^error:'){throw $line}
                if($line -match '^seed .*grid=(\d+)x(\d+)'){
                    $columns=[int]$Matches[1]; $rows=[int]$Matches[2]; $frame=0; $phase=0; $op='seed'
                }elseif($line -match '^frame=(\d+) phase=(\d+) op=(\w+)'){
                    $frame=[int]$Matches[1];$phase=[int]$Matches[2];$op=$Matches[3]
                }else{continue}
                    $clock=[Diagnostics.Stopwatch]::StartNew();Start-Sleep -Milliseconds 180
                    $obs=& "$PSScriptRoot\Measure-RexPage.ps1" -RexPid $RexPid -Columns $columns -Rows $rows -PageHash | ConvertFrom-Json
                    if($clock.ElapsedMilliseconds -ge 1700){throw 'Sample may cross frame boundary'}
                    if($mode -eq 'full'){$reference[$frame]=$obs.sha256}
                    $ok=$obs.sha256 -eq $reference[$frame]
                    if(!$ok){$failed=$true}
                    $samples+=([pscustomobject]@{workload=$case;mode=$mode;frame=$frame;phase=$phase;op=$op;roi=$obs.roi;sha256=$obs.sha256;matches_full=$ok} | ConvertTo-Json -Compress)
            }
            $p.WaitForExit();if($p.ExitCode -ne 0 -or $samples.Count -ne ($frames+1)){throw 'Incomplete compare run'}
        } finally {
            # Normally unwinds its own alternate screen/console guards within 5s.
            if(!$p.HasExited){[void]$p.WaitForExit(12000)}
            $p.Dispose()
        }
        $distinct=if($case -eq 'idle'){1}else{$frames}
        if($reference[0] -ne $reference[$frames] -or @($reference.Values | Select-Object -Unique).Count -ne $distinct){throw 'Full reference did not change/return to seed as expected'}
        if($NewResult){$samples | Add-Content -LiteralPath $NewResult -Encoding ascii}
        $samples
    }
}
if($failed){exit 2}
exit 0
