# Embedded in ttb.exe and run with Windows PowerShell. No caller-supplied URLs.
param([string] $Executable, [string] $InstalledVersion, [bool] $CheckOnly)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Get-Version([string] $Tag) {
    # Old releases retain their v-prefixed download paths, but version comparisons ignore the prefix.
    if ($Tag -cnotmatch '\Av?(?<version>(?<year>[1-9][0-9]{3})\.(?<month>[1-9]|1[0-2])\.(?<micro>0|[1-9][0-9]{0,19})(?<dev>-dev\.(?<n>0|[1-9][0-9]{0,19}))?)\z') { return }
    [pscustomobject]@{
        Tag = $Tag; Version = $Matches.version; Year = [int]$Matches.year; Month = [int]$Matches.month
        Micro = [decimal]$Matches.micro; Stable = !$Matches.dev; Dev = [decimal]$Matches.n
        Assets = $null
    }
}

function Assert-Version($Path, $Version) {
    $line = & $Path --version
    if ($LASTEXITCODE -ne 0 -or $line -isnot [string] -or $line -cne ('ttb ' + $Version)) {
        throw ('Expected ttb {0} at {1}.' -f $Version, $Path)
    }
}

$installed = Get-Version $InstalledVersion
if (!$installed) { throw ('Unrecognized installed version: ' + $InstalledVersion) }
$assetName = 'ttb-windows-x64.zip'
$request = @{ UseBasicParsing = $true; UserAgent = 'ttb-self-update'; TimeoutSec = 60 }
$candidates = @(
    $installed # Including this in the comparison prevents downgrades.
    $page = 1
    do {
        $uri = 'https://api.github.com/repos/zztkm/takumi-terminal-browser/releases?per_page=100&page=' + $page
        $releases = Invoke-RestMethod @request -Uri $uri
        foreach ($release in $releases) {
            if ($release.draft) { continue }
            $v = Get-Version $release.tag_name
            if (!$v -or $v.Stable -eq $release.prerelease -or ($installed.Stable -and !$v.Stable)) { continue }
            $v.Assets = $release.assets
            $v
        }
        $page++
    } while ($releases.Count -eq 100)
)
$latest = $candidates | Sort-Object Year, Month, Micro, Stable, Dev -Descending | Select-Object -First 1
if ($latest.Version -ceq $installed.Version) {
    'ttb {0}: already up to date.' -f $InstalledVersion
    return
}
$asset = @($latest.Assets | Where-Object { $_.name -ceq $assetName })
if ($asset.Count -ne 1 -or $asset[0].digest -cnotmatch '\Asha256:([a-f0-9]{64})\z') {
    throw ('Missing {0} or SHA-256 digest for {1}.' -f $assetName, $latest.Tag)
}
$digest = $Matches[1]
$version = $latest.Version
if ($CheckOnly) {
    'ttb {0} -> {1}' -f $InstalledVersion, $version
    return
}

$parent = [IO.Path]::GetDirectoryName($Executable)
# Replace the host first to detect a running browser before touching its DLLs;
# replace the CLI last so its version changes only after all companion files do.
$runtime = @('ttb-webview2-host.exe', 'Microsoft.Web.WebView2.Core.dll', 'WebView2Loader.dll')
$files = $runtime + @('README.md', 'README.ja.md', 'LICENSE', 'THIRD_PARTY.md', 'LICENSE.txt', 'NOTICE.txt', 'ttb.exe')
if ([IO.Path]::GetFileName($Executable) -ine 'ttb.exe' -or
    [IO.File]::Exists([IO.Path]::Combine($parent, 'ttb-webview2.paths'))) {
    throw 'Self update requires ttb.exe from the extracted release ZIP, not a source build.'
}
foreach ($name in $runtime) {
    if (![IO.File]::Exists([IO.Path]::Combine($parent, $name))) {
        throw ('Missing {0}. Extract the full release ZIP before running self update.' -f $name)
    }
}

$id = [guid]::NewGuid().ToString('N')
$stage = [IO.Path]::Combine($parent, '.ttb-update-' + $id)
$zip = [IO.Path]::Combine($stage, $assetName)
$backup = [IO.Path]::Combine($parent, ('.ttb-backup-{0}-{1}' -f $InstalledVersion, $id))
$null = [IO.Directory]::CreateDirectory($stage)
try {
    $uri = 'https://github.com/zztkm/takumi-terminal-browser/releases/download/{0}/{1}' -f $latest.Tag, $assetName
    # Give PowerShell only a fixed basename so special characters in the install path are literal.
    Push-Location -LiteralPath $stage
    try { Invoke-WebRequest @request -Uri $uri -OutFile $assetName }
    finally { Pop-Location }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash -ne $digest) { throw 'ZIP SHA-256 mismatch.' }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        if ($archive.Entries.Count -ne $files.Count) { throw 'Unexpected file layout in the release ZIP.' }
        foreach ($name in $files) {
            $entry = @($archive.Entries | Where-Object { $_.FullName -ceq $name })
            if ($entry.Count -ne 1 -or $entry[0].Length -le 0) {
                throw ('Expected one nonempty {0} at the root of the release ZIP.' -f $name)
            }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry[0], [IO.Path]::Combine($stage, $name))
        }
    } finally { $archive.Dispose() }
    Assert-Version ([IO.Path]::Combine($stage, 'ttb.exe')) $version

    # Match the marker checked by the browser. Serialize the version recheck and replacement.
    $lock = [IO.FileStream]::new([IO.Path]::Combine($parent, 'ttb.exe.update.lock'), [IO.FileMode]::CreateNew,
        [IO.FileAccess]::Write, [IO.FileShare]::None, 1, [IO.FileOptions]::DeleteOnClose)
    try {
        Assert-Version $Executable $InstalledVersion
        $null = [IO.Directory]::CreateDirectory($backup)
        $attempted = [Collections.Generic.List[object]]::new()
        try {
            foreach ($name in $files) {
                $item = [pscustomobject]@{
                    Target = [IO.Path]::Combine($parent, $name)
                    Backup = [IO.Path]::Combine($backup, $name)
                    Added = $false
                }
                $attempted.Add($item)
                $from = [IO.Path]::Combine($stage, $name)
                if ([IO.File]::Exists($item.Target)) {
                    # ReplaceFile renames the old image, including the running CLI, rather than truncating it.
                    [IO.File]::Replace($from, $item.Target, $item.Backup)
                } else {
                    [IO.File]::Move($from, $item.Target)
                    $item.Added = $true
                }
            }
        } catch {
            $failure = $_.Exception.Message
            $restoreErrors = @()
            for ($i = $attempted.Count - 1; $i -ge 0; $i--) {
                $item = $attempted[$i]
                try {
                    if ([IO.File]::Exists($item.Backup)) {
                        if ([IO.File]::Exists($item.Target)) {
                            [IO.File]::Replace($item.Backup, $item.Target, [NullString]::Value)
                        } else {
                            [IO.File]::Move($item.Backup, $item.Target)
                        }
                    } elseif ($item.Added) {
                        [IO.File]::Delete($item.Target)
                    }
                } catch {
                    $restoreErrors += $_.Exception.Message
                }
            }
            if ($restoreErrors) {
                throw ('Update failed: {0} Rollback incomplete. Remaining backups: {1}. {2}' -f $failure, $backup, ($restoreErrors -join '; '))
            }
            [IO.Directory]::Delete($backup)
            throw ('Update failed; previous files restored. Close any TTB browser sessions and retry. {0}' -f $failure)
        }
    } finally { $lock.Dispose() }
} finally {
    try { [IO.Directory]::Delete($stage, $true) }
    catch { Write-Warning ('Could not remove staging directory: ' + $stage) }
}
'Updated to ttb {0}. Previous files: {1}' -f $version, $backup
