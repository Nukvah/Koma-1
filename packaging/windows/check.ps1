# Installs Koma-1 on this computer, uses it, installs it again over itself
# and takes it away: what the installer promises, checked. For a computer
# that has none (CI's); it needs an administrator.
param(
    [Parameter(Mandatory)] [string] $Setup,
    # A library to find there at the first start (cargo xtask fixtures).
    [Parameter(Mandatory)] [string] $Library
)
$ErrorActionPreference = 'Stop'
# With a space in it, as people's folders have.
$data = "$env:SystemDrive\Koma library"
$program = "$env:ProgramFiles\Koma-1"

function Check([string] $what, $is) {
    if (-not $is) {
        Get-Content "$data\logs\koma.log" -Tail 60 -ErrorAction SilentlyContinue | Out-Host
        throw "NOT: $what"
    }
    Write-Output "ok: $what"
}
function Until([string] $what, [scriptblock] $is) {
    for ($i = 0; $i -lt 240; $i++) {
        try { if (& $is) { Write-Output "ok: $what"; return } } catch { }
        Start-Sleep -Milliseconds 500
    }
    Check $what $false
}
# The folder goes last, unquoted, as NSIS reads it: spaces and all.
function Install([string] $options) {
    $p = Start-Process $Setup "/S $options" -Wait -PassThru
    return $p.ExitCode
}
function Uninstall([string] $options) {
    # Run from where it is, it can be waited for.
    $copy = "$env:TEMP\koma-uninstall.exe"
    Copy-Item "$program\uninstall.exe" $copy -Force
    Start-Process $copy "/S $options _?=$program" -Wait
}
function Log { Get-Content "$data\logs\koma.log" -Raw }

# A folder with someone's own files in it is refused, and nothing installed.
$taken = "$env:SystemDrive\Holiday photos"
New-Item -ItemType Directory $taken | Out-Null
Set-Content "$taken\one.txt" 'x'
Check 'a folder with other files is refused' ((Install "/DATA=`"$taken`"") -ne 0)
Check 'and nothing is installed' (-not (Get-Service Koma-1 -ErrorAction SilentlyContinue))

# A library already there, to be read at the first start.
New-Item -ItemType Directory "$data\blobs" | Out-Null
Copy-Item -Recurse $Library "$data\library"
Check 'it installs' ((Install "/DATA=`"$data`"") -eq 0)
Check 'its notice is there' (Select-String -Quiet 'Copyright 2026 xzpy' "$program\licences\NOTICE")
$service = Get-Service Koma-1
Check 'its service runs' ($service.Status -eq 'Running')
Check 'and starts with the computer' ($service.StartType -eq 'Automatic')
$who = (Get-CimInstance Win32_Service -Filter "Name='Koma-1'").StartName
Check "under an account of its own ($who)" ($who -eq 'NT SERVICE\Koma-1')
$port = (Get-ItemProperty HKLM:\Software\Koma-1).Port
$at = "http://127.0.0.1:$port"
Until 'it answers' { (Invoke-WebRequest "$at/healthz").StatusCode -eq 200 }
Until 'its worker has read the library' { (Log).Contains('"worker: idle"') }
# CB7s are read in the sandbox: under this account too.
$scan = (Log) -split "`n" | Where-Object { $_.Contains('"msg":"scan: done"') } | ConvertFrom-Json
$books = (Get-ChildItem "$data\library" -Recurse -File -Include *.cbz, *.cb7).Count
Write-Output "read: $($scan.indexed) books, $($scan.failed) failed; $books archives there"
Check 'every book was read, CB7s in the sandbox too' ([int]$scan.failed -eq 0 -and [int]$scan.indexed -ge $books -and $books -gt 4)
Check 'the firewall lets the network in' (Get-NetFirewallRule -DisplayName Koma-1)

$users = 'S-1-5-32-545'
$may = { param($path) (Get-Acl $path).GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier]).IdentityReference.Value }
Check 'the databases are not for everyone' (-not ((& $may "$data\accounts.db") -contains $users))
Check 'the setup code is' ((& $may "$data\start\setup-code") -contains $users)

# The first page, as the icon opens it.
$code = (Get-Content "$data\start\setup-code" -Raw).Trim()
$page = (Invoke-WebRequest "$at/setup?code=$code").Content
Check 'the first page has the code already' ($page.Contains("name=`"code`" value=`"$code`"") -and -not $page.Contains('docker'))
$form = @{ code = $code; name = 'mirelle'; password = 'starfall-moonforge'; again = 'starfall-moonforge' }
$made = Invoke-WebRequest "$at/setup" -Method Post -Body $form -Headers @{ Origin = $at } -SessionVariable session
Check 'the account is made' ($made.StatusCode -eq 200)
Until 'the setup code is gone' { -not (Test-Path "$data\start\setup-code") }

# The icon.
$icon = Start-Process "$program\Koma-1.exe" '--icon' -PassThru
Start-Sleep 3
Check 'the icon stays' (-not $icon.HasExited)

# Over itself: asked for nothing, everything there.
Check 'it installs over itself' ((Install '') -eq 0)
Check 'the icon was closed for it' $icon.HasExited
Until 'it answers again' { (Invoke-WebRequest "$at/healthz").StatusCode -eq 200 }
Check 'both stopped in order' ((Log).Contains('"worker: stopped"') -and (Log).Contains('"serve: stopped"'))
Check 'the account is still there' ((Invoke-WebRequest "$at/setup").Content -match 'action="/signin"')

# An update that cannot be made leaves the version that was there running.
# Its files are held open, as by another program: they cannot change places.
$before = (Get-FileHash "$program\koma.exe").Hash
$held = [System.IO.File]::Open("$program\Koma-1.exe", 'Open', 'Read', 'Read')
Check 'an update of files in use fails' ((Install '/UPDATE') -eq 2)
$held.Close()
Check 'and the old program is back' ((Get-FileHash "$program\koma.exe").Hash -eq $before)
Until 'and answers' { (Invoke-WebRequest "$at/healthz").StatusCode -eq 200 }
# One that does not start: the service is told to start something else.
$starts = 'HKLM:\SYSTEM\CurrentControlSet\Services\Koma-1'
$path = (Get-ItemProperty $starts).ImagePath
sc.exe config Koma-1 binPath= "$env:SystemRoot\System32\where.exe" | Out-Host
Check 'an update that does not start fails' ((Install '/UPDATE') -eq 2)
Set-ItemProperty $starts ImagePath $path
Start-Service Koma-1
Until 'the version that was there still works' { (Invoke-WebRequest "$at/healthz").StatusCode -eq 200 }
Check 'nothing is left of either' (-not (Get-ChildItem "$program\*.tmp", "$program\*.new"))
Check 'and the next update works' ((Install '/UPDATE') -eq 0)
Until 'it answers once updated' { (Invoke-WebRequest "$at/healthz").StatusCode -eq 200 }

# Crashed, it is started again.
Get-Process koma | Stop-Process -Force
Until 'it comes back after a crash' { (Invoke-WebRequest "$at/healthz").StatusCode -eq 200 }

Uninstall ''
Check 'the service is gone' (-not (Get-Service Koma-1 -ErrorAction SilentlyContinue))
Check 'the program is gone' (-not (Test-Path $program))
Check 'the library is kept' (Test-Path "$data\koma.db")
Check 'it installs again on the same library' ((Install '') -eq 0)
$port = (Get-ItemProperty HKLM:\Software\Koma-1).Port
Until 'with the account it had' { (Invoke-WebRequest "http://127.0.0.1:$port/setup").Content -match 'action="/signin"' }
Uninstall '/DELETELIBRARY'
Check 'the library is gone when asked' (-not (Test-Path $data))
