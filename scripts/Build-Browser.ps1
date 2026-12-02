# Optional browser target. No downloads, installs, registry writes or copying VS DLLs.
# -SdkRoot accepts an already unpacked official Microsoft.Web.WebView2 NuGet package.
param([string]$SdkRoot)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot\..").Path
if($SdkRoot){
    $sdk=(Resolve-Path $SdkRoot).Path
    $core="$sdk\lib\net462\Microsoft.Web.WebView2.Core.dll"
    $native="$sdk\runtimes\win-x64\native"
}else{
    # Use SDK binaries already present on this developer machine; they are not redistributed.
    $core=$null
    foreach($v in '18','2022') {foreach($edition in 'Community','Professional','Enterprise'){
        $d="$env:ProgramFiles\Microsoft Visual Studio\$v\$edition\Common7\IDE\PrivateAssemblies"
        if(!$core -and (Test-Path "$d\WebView2Loader.dll") -and (Test-Path "$d\Microsoft.Web.WebView2.Core.dll")){$core="$d\Microsoft.Web.WebView2.Core.dll";$native=$d}
    }}
}
if(!$core -or !(Test-Path $core) -or !(Test-Path "$native\WebView2Loader.dll")){throw 'No suitable WebView2 SDK. Supply -SdkRoot pointing at an existing Microsoft.Web.WebView2 SDK. The runtime alone is not the SDK.'}
$csc="$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
Push-Location $repo
try{
    cargo build --release --locked --offline
    if($LASTEXITCODE){throw 'Rust build failed'}
    $target=cargo metadata --no-deps --offline --format-version 1 | ConvertFrom-Json
    $bin=Join-Path $target.target_directory 'release'
    & $csc /nologo /warn:4 /warnaserror+ /platform:x64 /optimize+ /target:exe "/out:$bin\terminal-browser-host.exe" "/reference:$core" /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Web.Extensions.dll browser\WebHost.cs
    if($LASTEXITCODE){throw 'WebView2 bridge build failed (use a recent .NET Framework WebView2 SDK)'}
    [IO.File]::WriteAllLines("$bin\webview2.paths",[string[]]@($core,$native))
    Write-Output "Built $bin\kitty-probe.exe browse (WebView2 SDK $([Reflection.AssemblyName]::GetAssemblyName($core).Version))"
}finally{Pop-Location}
