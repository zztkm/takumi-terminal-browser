# Start this observer BEFORE starting bench in a dedicated, visible Rex window.
# Only the explicitly specified test window is resized. No keys are sent.
param(
    [Parameter(Mandatory)][int]$RexPid,
    [Parameter(Mandatory)][string]$NewLog,
    [ValidateRange(400,4096)][int]$Width=1200,
    [ValidateRange(300,2160)][int]$Height=850
)
$ErrorActionPreference = 'Stop'
$file=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($NewLog)
if(Test-Path -LiteralPath $file){ throw 'Use a new bench log (stale samples are not valid).' }
$p=Get-Process -Id $RexPid
if($p.ProcessName -ine 'rex' -or !$p.MainWindowHandle){ throw 'Expected the PID of your dedicated Rex test GUI.' }
$hwnd=$p.MainWindowHandle
if(-not ('PageResizeTest' -as [type])){
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class PageResizeTest {
    public struct Rect { public int L,T,R,B; }
    [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("user32")] public static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int ht,uint flags);
    [DllImport("user32")] public static extern bool IsZoomed(IntPtr h);
    [DllImport("user32")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
}
"@
}
function CurrentLog {
    if(!(Test-Path -LiteralPath $file)){ return '' }
    $f=[IO.File]::Open($file,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::ReadWrite)
    try {
        if($f.Length -gt 524288){throw 'Not a bench log'}
        $r=[IO.StreamReader]::new($f); return $r.ReadToEnd()
    } finally { $f.Dispose() }
}
function WaitLine([string]$pattern){
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while($clock.Elapsed.TotalSeconds -lt 40){
        $data=CurrentLog
        if($data -match $pattern){return $Matches[0]}
        if($data -match '(?m)^(error:|keys expected=)'){throw "Bench ended before $pattern"}
        Start-Sleep -Milliseconds 5
    }
    throw "Timed out: $pattern"
}
function ResizeTestWindow($w,$h){
    if($p.HasExited -or $p.MainWindowHandle -ne $hwnd){throw 'Test window no longer exists'}
    if(![PageResizeTest]::SetWindowPos($hwnd,[IntPtr]::Zero,0,0,$w,$h,0x16)){throw 'SetWindowPos failed'}
}
function SampleFrame($n,$phase){
    $line=WaitLine "(?m)^frame=$n chunks=[^\r\n]+post_grid=\d+x\d+[^\r\n]*(?=\r?\n)"
    if($line -notmatch 'post_grid=(\d+)x(\d+)'){throw 'Missing geometry'}
    $cols=[int]$Matches[1]; $rows=[int]$Matches[2]
    Start-Sleep -Milliseconds 180
    $obs=& "$PSScriptRoot\Measure-RexPage.ps1" -RexPid $RexPid -Columns $cols -Rows $rows -Phase $phase | ConvertFrom-Json
    if((CurrentLog) -match "(?m)^begin frame=$($n+1) "){throw 'Sample crossed frame boundary. Use --interval-ms 3000.'}
    [pscustomobject]@{frame=$n; observation=$obs} | ConvertTo-Json -Depth 3 -Compress
}
$old=[PageResizeTest]::SetThreadDpiAwarenessContext([IntPtr](-4))
$changed=$false
try {
    $rect=New-Object PageResizeTest+Rect
    if([PageResizeTest]::IsIconic($hwnd) -or [PageResizeTest]::IsZoomed($hwnd) -or ![PageResizeTest]::GetWindowRect($hwnd,[ref]$rect)){throw 'Use a normal, non-maximized test window.'}
    $ow=$rect.R-$rect.L; $oh=$rect.B-$rect.T
    if($Width -ge $ow -or $Height -ge $oh){throw "Choose a smaller size than ${ow}x${oh}."}
    SampleFrame 1 blue
    [void](WaitLine '(?m)^begin frame=2 '); $changed=$true; ResizeTestWindow $Width $Height
    SampleFrame 2 orange
    SampleFrame 3 blue
    [void](WaitLine '(?m)^begin frame=4 '); ResizeTestWindow $ow $oh
    SampleFrame 4 orange
    SampleFrame 5 blue
} finally {
    try {if($changed -and !$p.HasExited){ResizeTestWindow $ow $oh}} finally {
        if($old -ne [IntPtr]::Zero){[void][PageResizeTest]::SetThreadDpiAwarenessContext($old)}
    }
}
# A mismatching measured frame is data, not an observer failure.
exit 0
