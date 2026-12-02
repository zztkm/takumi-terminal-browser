# Convert the complete Measure-RexDamage.cmd matrix to objects, e.g.
# .\scripts\Export-RexDamage.ps1 target\logs | Export-Csv -NoTypeInformation -NoClobber results.csv
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference='Stop'
foreach($case in 'blink','input','scroll','idle','mixed'){
    foreach($mode in 'full','dirty','auto'){
        foreach($run in 1..3){
            $path=Join-Path $Directory "$case-$mode-$run.log"
            $rows=@(); $seenSeed=$false; $done=$false; $wireSum=0L
            foreach($line in (Get-Content -LiteralPath $path)){
                if($line -match '^error:'){throw "Failed ${path}: $line"}
                if($line -match "^seed mode=$mode case=$case grid=(\d+x\d+) cell=(\d+x\d+) "){
                    $grid=$Matches[1]; $cell=$Matches[2]; $seenSeed=$true
                }elseif($line -match '^frame='){
                    $kv=ConvertFrom-StringData ($line.Replace(' ',"`n"))
                    if(!$seenSeed -or $done -or [int]$kv.frame -ne ($rows.Count+1) -or ($kv.op -eq 'skip') -ne ($kv.tx_ack_ms -eq 'NA')){throw "Invalid frame in $path"}
                    $wireSum+=[long]$kv.wire
                    $r=[ordered]@{workload=$case;mode=$mode;run=$run;grid=$grid;cell=$cell}
                    foreach($key in 'frame','phase','op','raw','wire','chunks','prep_ms','send_ms','tx_ack_ms','total_ms'){$r[$key]=$kv[$key]}
                    $rows+=[pscustomobject]$r
                }elseif($line -match '^summary n=20 wire_sum=(\d+) '){$done=($wireSum -eq [long]$Matches[1])}
            }
            if(!$done -or $rows.Count -ne 20){throw "Incomplete run: $path"}
            $rows
        }
    }
}
