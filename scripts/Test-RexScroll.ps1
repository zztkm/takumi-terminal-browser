# Run INSIDE the dedicated visible Rex window, WITHOUT redirecting stdout or stdin.
param([Parameter(Mandatory)][int]$RexPid,[Parameter(Mandatory)][ValidateSet('cached','refill','ring','omit-band')][string]$Mode,[Parameter(Mandatory)][string]$NewDirectory)
$ErrorActionPreference='Stop'
$window=Get-Process -Id $RexPid
if($window.ProcessName -ne 'rex' -or !$window.MainWindowHandle){throw 'Specify the dedicated Rex GUI PID'}
$dir=(New-Item -ItemType Directory -Path $NewDirectory -ErrorAction Stop).FullName
if(!('ScrollObserver' -as [type])){Add-Type -Path "$PSScriptRoot\ScrollObserver.cs" -ReferencedAssemblies System.Drawing}
$si=New-Object Diagnostics.ProcessStartInfo
$si.FileName=(Resolve-Path "$PSScriptRoot\..\target\release\kitty-probe.exe").Path
$si.Arguments="scroll $Mode"; $si.UseShellExecute=$false; $si.RedirectStandardError=$true
$p=[Diagnostics.Process]::Start($si)
try{
    $first=$p.StandardError.ReadLineAsync();if(!$first.Wait(15000)){throw 'No READY line'};$ready=$first.Result
    $tail=$p.StandardError.ReadToEndAsync() # drain concurrently; pipe backpressure would distort pacing
    if($ready -notmatch '^READY .*grid=(\d+)x(\d+) cell=(\d+)x(\d+) '){throw "Not ready: $ready"}
    $meta=[ScrollObserver]::Run($window.MainWindowHandle,$p,[int]$Matches[1],[int]$Matches[2],[int]$Matches[3],[int]$Matches[4],"$dir\samples.csv")
    $meta | Set-Content -Encoding ascii "$dir\capture.log"
}finally{
    if($p.WaitForExit(15000) -and $tail){@($ready,$tail.Result.TrimEnd()) | Set-Content -Encoding ascii "$dir\sender.log"}
    $ok=$p.HasExited -and $p.ExitCode -eq 0;$p.Dispose()
}
if(!$ok){throw 'Producer failed'}
$result=& "$PSScriptRoot\Measure-RexScrollResult.ps1" $dir
$result
if($Mode -eq 'omit-band'){
    if($result.missing -ne '151;179;207' -or !$result.invalid_samples){exit 2}
}elseif(!$result.verified){exit 2}
exit 0
