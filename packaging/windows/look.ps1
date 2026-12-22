# Clicks through the installer as a person would and takes a picture of each
# page: how it looks on Windows itself, for whoever reviews a change to it.
# Takes Koma-1 and its library away again.
param(
    [Parameter(Mandatory)] [string] $Setup,
    [Parameter(Mandatory)] [string] $Pictures
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$keys = New-Object -ComObject WScript.Shell
New-Item -ItemType Directory -Force $Pictures | Out-Null
$Pictures = (Resolve-Path $Pictures).Path

function Picture([string] $name) {
    Start-Sleep 2
    $all = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $to = New-Object System.Drawing.Bitmap $all.Width, $all.Height
    [System.Drawing.Graphics]::FromImage($to).CopyFromScreen($all.Location, [System.Drawing.Point]::Empty, $all.Size)
    $to.Save("$Pictures\$name.png")
}
function Press([string] $what, [string] $window = 'Koma-1') {
    if (-not $keys.AppActivate($window)) { Write-Output "no window called $window" }
    Start-Sleep -Milliseconds 500
    $keys.SendKeys($what)
}

$p = Start-Process $Setup -PassThru
Start-Sleep 5
Picture '1-welcome'
Press '{ENTER}'
Picture '2-folder'
Press '{ENTER}'
Picture '3-devices'
Press '{ENTER}'
Start-Sleep 25
Picture '4-done'
# Finish opens the browser on the first page.
Press '{ENTER}'
Start-Sleep 15
Picture '5-browser'
$p.WaitForExit(20000) | Out-Null

$un = "$env:TEMP\koma-look-uninstall.exe"
Copy-Item "$env:ProgramFiles\Koma-1\uninstall.exe" $un -Force
$p = Start-Process $un "_?=$env:ProgramFiles\Koma-1" -PassThru
Start-Sleep 4
Picture '6-uninstall'
Press '{ENTER}'
Picture '7-uninstall-library'
# Delete the library: chosen, then confirmed.
$library = (Get-ItemProperty HKLM:\Software\Koma-1).Data
Press '%d'
Press '{ENTER}'
Picture '8-uninstall-warning'
Write-Output "before the answer, the library is there: $(Test-Path $library)"
Press 'y'
Start-Sleep 10
Picture '9-uninstalled'
Write-Output "after it, the library is there: $(Test-Path $library)"
Press '{ENTER}'
$p.WaitForExit(20000) | Out-Null
Start-Process $un "/S /DELETELIBRARY _?=$env:ProgramFiles\Koma-1" -Wait
Get-Process msedge, firefox, chrome, iexplore -ErrorAction SilentlyContinue | Stop-Process -Force
