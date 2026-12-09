# Optional browser target. No downloads, installs or registry writes.
# -Package creates a portable Windows x64 ZIP and requires the official NuGet SDK.
param([string]$SdkRoot, [switch]$Package)
$ErrorActionPreference='Stop'
if($Package -and !$SdkRoot){throw '-Package requires -SdkRoot pointing at the unpacked official Microsoft.Web.WebView2 NuGet package.'}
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
$targetArgs=@()
$profileDir='release'
if($Package){
    $sdkNotices=@("$sdk\LICENSE.txt", "$sdk\NOTICE.txt")
    foreach($file in $sdkNotices){
        if(!(Test-Path -LiteralPath $file -PathType Leaf)){throw "Missing SDK redistribution document: $file"}
    }
    $targetArgs=@('--target', 'x86_64-pc-windows-msvc')
    $profileDir='x86_64-pc-windows-msvc\release'
}
$csc="$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
Push-Location $repo
try{
    cargo build --release --locked --offline @targetArgs
    if($LASTEXITCODE){throw 'Rust build failed'}
    $metadata=cargo metadata --locked --no-deps --offline --format-version 1
    if($LASTEXITCODE){throw 'Cargo metadata failed'}
    $target=($metadata | ConvertFrom-Json).target_directory
    $bin=Join-Path $target $profileDir
    & $csc /nologo /warn:4 /warnaserror+ /platform:x64 /optimize+ /target:exe "/out:$bin\ttb-webview2-host.exe" "/reference:$core" /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Web.Extensions.dll browser\WebHost.cs browser\Toolbar.cs
    if($LASTEXITCODE){throw 'WebView2 bridge build failed (use a recent .NET Framework WebView2 SDK)'}
    if($Package){
        $zip=Join-Path $target 'ttb-windows-x64.zip'
        $files=@("$bin\ttb.exe", "$bin\ttb-webview2-host.exe", $core, "$native\WebView2Loader.dll",
                 'README.md', 'README.ja.md', 'LICENSE', 'THIRD_PARTY.md') + $sdkNotices
        Compress-Archive -LiteralPath $files -DestinationPath $zip -Force
        Write-Output "Packaged $zip"
    }else{
        [IO.File]::WriteAllLines("$bin\ttb-webview2.paths",[string[]]@($core,$native))
        Write-Output "Built $bin\ttb.exe browse (WebView2 SDK $([Reflection.AssemblyName]::GetAssemblyName($core).Version))"
    }
}finally{Pop-Location}
