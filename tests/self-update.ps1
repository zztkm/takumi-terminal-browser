# Exercise the embedded script against the real release ZIP without contacting GitHub.
param([Parameter(Mandatory)][string] $Zip)
$ErrorActionPreference = 'Stop'
$update = Join-Path $PSScriptRoot '../src/self-update.ps1'
$zipPath = (Resolve-Path -LiteralPath $Zip).Path
$root = [IO.Path]::Combine([IO.Path]::GetTempPath(), ('ttb-test-' + [guid]::NewGuid().ToString('N')))
$dir = [IO.Path]::Combine($root, 'TTB''s [copy] & test')
$target = [IO.Path]::Combine($dir, 'ttb.exe')
$unpacked = [IO.Path]::Combine($root, 'release')
$old = '2000.1.0-dev.0'
$assetName = 'ttb-windows-x64.zip'
$script:downloads = 0

function Release($tag, $pre, $draft = $false) {
    @{ tag_name = $tag; prerelease = $pre; draft = $draft; assets = @(
        @{ name = $assetName; digest = 'sha256:' + ('0' * 64) }
    ) }
}
function Invoke-RestMethod($Uri) {
    $prefix = 'https://api.github.com/repos/zztkm/takumi-terminal-browser/releases?per_page=100&page='
    if ($Uri -ceq ($prefix + '1')) { return ,$pageOne }
    if ($Uri -ceq ($prefix + '2')) { return ,$pageTwo }
    throw ('Unexpected API request: ' + $Uri)
}
function Invoke-WebRequest($Uri, $OutFile) {
    if ($Uri -cne ('https://github.com/zztkm/takumi-terminal-browser/releases/download/{0}/{1}' -f $downloadTag, $assetName) -or
        $OutFile -cne $assetName) {
        throw ('Unexpected download request: ' + $Uri)
    }
    $script:downloads++
    [IO.File]::Copy($downloadPath, [IO.Path]::Combine($PWD.Path, $OutFile))
}
function Assert-Check($current, $expected) {
    $result = & $update $target $current $true
    if ($result -cne $expected -or $script:downloads) { throw ('Unexpected check result: ' + $result) }
}
function Snapshot($path) {
    Get-ChildItem -LiteralPath $path -Force | ForEach-Object {
        if ($_.PSIsContainer) { 'directory:{0}' -f $_.Name }
        else { '{0}:{1}' -f $_.Name, (Get-FileHash -LiteralPath $_.FullName).Hash }
    }
}
function Assert-UnchangedOnError($message, $current = $old) {
    $before = @(Snapshot $dir)
    $failure = $null
    try { & $update $target $current $false | Out-Null }
    catch { $failure = $_.Exception.Message }
    if (!$failure -or !$failure.Contains($message)) { throw ('Unexpected result: ' + $failure) }
    if (Compare-Object $before @(Snapshot $dir) -CaseSensitive) { throw 'Failed update changed the installation' }
}

$null = [IO.Directory]::CreateDirectory($dir)
try {
    $pageOne = @(
        Release 'v2000.1.0-dev.0' $true
        Release '2000.1.0-dev.0' $true
        Release '2000.1.0-dev.01' $true
        Release 'v2000.1.1-dev' $true
        Release 'V2000.1.2-dev.0' $true
    )
    Assert-Check $old ('ttb ' + $old + ': already up to date.')
    $pageOne += Release 'v2000.1.0-dev.2' $true
    Assert-Check $old ('ttb ' + $old + ' -> 2000.1.0-dev.2')

    $pageOne = @(Release 'v2001.1.0-dev.2' $true) * 100
    $pageTwo = @(
        Release 'v2000.12.0' $false
        Release '2001.1.0-dev.10' $true
        Release '2001.2.0' $false $true
        Release '2002.1.0-dev.1' $false
        Release '2002.1.0' $true
        Release 'v2003.01.0' $false
    )
    Assert-Check $old ('ttb ' + $old + ' -> 2001.1.0-dev.10')
    Assert-Check '2000.12.0' 'ttb 2000.12.0: already up to date.'
    Assert-Check '2002.1.0-dev.0' 'ttb 2002.1.0-dev.0: already up to date.'
    $pageTwo += Release '2001.1.0' $false
    Assert-Check '2001.1.0-dev.10' 'ttb 2001.1.0-dev.10 -> 2001.1.0'
    Assert-Check '2000.12.0' 'ttb 2000.12.0 -> 2001.1.0'
    $pageOne = @()
    Assert-Check $old ('ttb ' + $old + ': already up to date.')

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $unpacked)
    $image = [IO.Path]::Combine($unpacked, 'ttb.exe')
    $line = & $image --version
    if ($LASTEXITCODE -ne 0 -or $line -cnotmatch '\Attb (\S+)\z') { throw 'Expected a version in the release ZIP' }
    $version = $Matches[1]
    $downloadTag = $version
    $downloadPath = $zipPath
    $candidate = Release $downloadTag ($version.Contains('-dev'))
    $pageOne = @($candidate)
    $asset = $candidate.assets[0]
    $hash = 'sha256:' + (Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()

    # Old files have distinct contents; README.ja.md is missing to exercise creating and rolling it back.
    foreach ($file in [IO.Directory]::GetFiles($unpacked)) {
        $name = [IO.Path]::GetFileName($file)
        if ($name -notin 'ttb.exe', 'README.ja.md') { [IO.File]::WriteAllText([IO.Path]::Combine($dir, $name), ('old ' + $name)) }
    }
    $source = [IO.Path]::Combine($root, 'OldTtb.cs')
    [IO.File]::WriteAllText($source, @"
using System;
class OldTtb {
    static void Main(string[] args) {
        if (args[0] == "--version") Console.WriteLine("ttb $old");
        else { Console.WriteLine("ready"); Console.ReadLine(); }
    }
}
"@)
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
    & $csc /nologo /platform:x64 "/out:$target" $source
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the old CLI fixture' }

    $asset.digest = $null
    Assert-UnchangedOnError 'or SHA-256 digest'
    if ($downloads) { throw 'Downloaded without a digest' }
    $asset.digest = 'sha256:' + ('0' * 64)
    Assert-UnchangedOnError 'ZIP SHA-256 mismatch'

    $downloadPath = [IO.Path]::Combine($root, 'bad.zip')
    [IO.File]::Copy($zipPath, $downloadPath)
    $archive = [IO.Compression.ZipFile]::Open($downloadPath, 'Update')
    try {
        $archive.GetEntry('WebView2Loader.dll').Delete()
        $null = $archive.CreateEntry('../WebView2Loader.dll')
    } finally { $archive.Dispose() }
    $asset.digest = 'sha256:' + (Get-FileHash -LiteralPath $downloadPath).Hash.ToLowerInvariant()
    Assert-UnchangedOnError 'WebView2Loader.dll at the root'
    if ([IO.File]::Exists([IO.Path]::Combine($root, 'WebView2Loader.dll'))) { throw 'ZIP traversal wrote a file' }
    $downloadPath = $zipPath
    $asset.digest = $hash

    $pageOne = @(Release 'v2099.1.0-dev.0' $true)
    $pageOne[0].assets[0].digest = $hash
    $downloadTag = $pageOne[0].tag_name
    Assert-UnchangedOnError 'Expected ttb 2099.1.0-dev.0'
    $pageOne = @($candidate)
    $downloadTag = $candidate.tag_name
    Assert-UnchangedOnError 'Expected ttb 2000.1.1-dev.0' '2000.1.1-dev.0'

    $paths = [IO.Path]::Combine($dir, 'ttb-webview2.paths')
    [IO.File]::WriteAllText($paths, 'source build marker')
    $count = $downloads
    Assert-UnchangedOnError 'not a source build'
    if ($downloads -ne $count) { throw 'Downloaded for a source installation' }
    [IO.File]::Delete($paths)

    # A browser holds its host open. Also test rollback after several files were changed.
    $busy = [IO.File]::OpenRead([IO.Path]::Combine($dir, 'ttb-webview2-host.exe'))
    try { Assert-UnchangedOnError 'previous files restored' } finally { $busy.Dispose() }
    $busy = [IO.File]::OpenRead([IO.Path]::Combine($dir, 'LICENSE.txt'))
    try { Assert-UnchangedOnError 'previous files restored' } finally { $busy.Dispose() }

    $before = @(Snapshot $dir)
    $start = [Diagnostics.ProcessStartInfo]::new($target, 'hold')
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $process = [Diagnostics.Process]::Start($start)
    try {
        if ($process.StandardOutput.ReadLine() -cne 'ready') { throw 'Old CLI not running' }
        & $update $target $old $false
        if ($process.HasExited) { throw 'Update stopped the old process' }
    } finally {
        $process.StandardInput.Close()
        if (!$process.WaitForExit(5000)) { $process.Kill(); $process.WaitForExit() }
        $process.Dispose()
    }
    $backups = [IO.Directory]::GetDirectories($dir, '.ttb-backup-*')
    if ($backups.Count -ne 1 -or (Compare-Object $before @(Snapshot $backups[0]) -CaseSensitive)) {
        throw 'Backup does not match the old installation'
    }
    if (Compare-Object @(Snapshot $unpacked) @(Snapshot $dir | Where-Object { $_ -cnotlike 'directory:.ttb-backup-*' }) -CaseSensitive) {
        throw 'Installation does not match the release ZIP'
    }
    if ((& $target --version) -cne ('ttb ' + $version)) { throw 'Updated executable did not report the new version' }
} finally {
    [IO.Directory]::Delete($root, $true)
}
