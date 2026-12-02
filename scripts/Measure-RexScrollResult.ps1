# Summarise one completed Test-RexScroll.ps1 run. Nearest-rank percentiles.
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference='Stop'
function Quantile($values,[double]$q){$v=@($values | Sort-Object);if($v.Count){[math]::Round($v[[math]::Ceiling($v.Count*$q)-1],3)}}
$lines=Get-Content -LiteralPath "$Directory/sender.log"
if($lines[0] -notmatch '^READY mode=([\w-]+) '){throw 'No READY record'};$mode=$Matches[1]
$sender=@(foreach($l in $lines){if($l -like 'frame=*'){ConvertFrom-StringData ($l.Replace(' ',"`n"))}})
if($sender.Count -ne 300 -or 'complete frames=300' -notin $lines){throw 'Incomplete producer'}
$service=@();$band=@();$wire=@()
for($i=0;$i -lt $sender.Count;$i++){
    $v=$sender[$i];if([int]$v.frame -ne $i+1 -or [int]$v.y -ne 19*($i+1)){throw 'Bad sender sequence'}
    $service+=[double]$v.done_ms-[double]$v.start_ms;$band+=[double]$v.band_ms;$wire+=[long]$v.put_bytes+[long]$v.band_bytes
}
$a=@(Import-Csv -LiteralPath "$Directory/samples.csv")
# Only score motion. Samples of the initial hold and terminal cleanup aren't motion frames.
$first=$null;$last=$null;$seed=$false
for($i=0;$i -lt $a.Count;$i++){
    $r=$a[$i];$t=[int]$r.top;$m=[int]$r.middle;$b=[int]$r.bottom
    if($t -eq 0 -and $m -eq 28 -and $b -eq 56 -and $null -eq $first){$seed=$true}
    if(($t -gt 0 -and $t -le 300) -or ($m -gt 28 -and $m -le 328) -or ($b -gt 56 -and $b -le 356)){
        if($null -eq $first){$first=$i};$last=$i
        if($t -eq 300 -and $m -eq 328 -and $b -eq 356){break}
    }
}
if(!$seed -or $null -eq $first -or $first -eq $last){throw 'Seed or moving display not measurable (not a pass)'}
$seen=@{};$events=@();$poll=@();$bad=0;$reverse=0;$prev=0
for($i=$first;$i -le $last;$i++){
    $r=$a[$i];$t=[int]$r.top;$end=[double]$r.end_ms
    if($i -gt $first){$poll+=$end-[double]$a[$i-1].end_ms}
    if($t -lt 1 -or $t -gt 300 -or [int]$r.middle -ne $t+28 -or [int]$r.bottom -ne $t+56){$bad++;continue}
    if($t -lt $prev){$reverse++};$prev=$t
    if(!$seen.ContainsKey($t)){$seen[$t]=$end;$events+=$end}
}
$gaps=@(for($i=1;$i -lt $events.Count;$i++){$events[$i]-$events[$i-1]})
$missing=@(1..300 | Where-Object {!$seen.ContainsKey($_)})
if($events.Count -lt 2){throw 'Not enough distinct visible positions'}
$fps=1000*($events.Count-1)/($events[-1]-$events[0]);$hz=1000*($last-$first)/([double]$a[$last].end_ms-[double]$a[$first].end_ms)
[pscustomobject][ordered]@{
    trial=(Split-Path -Leaf $Directory); mode=$mode; acked_puts=$sender.Count; seen=$seen.Count; missing=($missing -join ';'); invalid_samples=$bad; reverse=$reverse
    observed_fps=[math]::Round($fps,3); gap_p50_ms=(Quantile $gaps .5); gap_p95_ms=(Quantile $gaps .95); gap_max_ms=(Quantile $gaps 1)
    sample_hz=[math]::Round($hz,2); sample_gap_max_ms=(Quantile $poll 1); service_p95_ms=(Quantile $service .95); band_p95_ms=(Quantile $band .95); wire_bytes_per_update=[math]::Round(($wire|Measure-Object -Average).Average,1)
    verified=($seen.Count -eq 300 -and !$bad -and !$reverse -and $fps -ge 29.7 -and $fps -le 30.3 -and $hz -ge 60)
}
