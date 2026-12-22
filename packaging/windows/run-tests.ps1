# Runs the tests built on Linux (.github/workflows/windows.yml) on Windows.
# A test knows its koma.exe and its files by the path they were built at,
# /home/runner/work/…, which on Windows is a path on the drive in use: put
# there, they are found.
param([Parameter(Mandatory)] [string] $Handed)
$ErrorActionPreference = 'Stop'

$built = '/home/runner/work/Koma-1/Koma-1'
$debug = "$built/target/x86_64-pc-windows-gnu/debug"
New-Item -ItemType Directory -Force $debug | Out-Null
Copy-Item -Recurse -Force crates, docs "$built/"
Copy-Item "$Handed/koma.exe" "$debug/koma.exe"
New-Item -ItemType Directory -Force "$debug/deps" | Out-Null
$tests = Get-ChildItem "$Handed/tests/*.exe"
$tests | Copy-Item -Destination "$debug/deps/"

$failed = @()
foreach ($t in $tests) {
    Write-Output "::group::$($t.BaseName)"
    Push-Location "$built/crates/koma"
    & "$debug/deps/$($t.Name)"
    $ok = $LASTEXITCODE -eq 0
    Pop-Location
    Write-Output '::endgroup::'
    if (-not $ok) { $failed += $t.BaseName }
}
if ($failed) { throw "failed: $($failed -join ', ')" }
Write-Output "$($tests.Count) test programs passed"
