$classify = Join-Path $PSScriptRoot '../scripts/is-prerelease.ps1'

foreach ($version in '2026.12.0-dev.0', '2026.12.0-dev.1', '2026.12.0-dev.10', '2026.12.1-dev.0') {
    if (-not (& $classify -Tag $version -PackageVersion $version)) {
        throw "Expected a prerelease for $version"
    }
}
if ((& $classify -Tag '2027.1.0' -PackageVersion '2027.1.0') -ne $false) {
    throw 'Expected a stable release for the matching tag without a suffix'
}

function Assert-Rejected($tag, $version) {
    try { & $classify -Tag $tag -PackageVersion $version | Out-Null }
    catch { return }
    throw "Expected rejection: tag '$tag', package '$version'"
}

foreach ($version in '2026.12.0-dev', '2026.12.0-dev.00', '2026.12.0-dev.01',
                     '2026.12.0-dev.x', '2026.12.0-DEV.0',
                     '2026.12.0-rc.1', '2026.12.0+metadata', '2026.12.01', '2026.0.0', '2026.13.0',
                     '2027.01.0', '0.1.0') {
    Assert-Rejected $version $version
}
Assert-Rejected '2026.12.0' '2026.12.0-dev.1'
Assert-Rejected '2026.12.0-dev.2' '2026.12.0-dev.1'
Assert-Rejected 'v2026.12.0' '2026.12.0'
Assert-Rejected 'V2026.12.0' '2026.12.0'
Assert-Rejected 'v2026.12.0-dev.1' '2026.12.0-dev.1'
