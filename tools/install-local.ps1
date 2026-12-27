# Manual install into rustyfiles' add-ons folder, mirroring what rustyfiles itself does on Install
# (docs/addons.md there: <add-ons>\rf-git-dock\<version>\rf-git-dock.exe + installed.json beside it).
#
#   .\tools\install-local.ps1                 packs a local zip (package.ps1, no -Repo) and installs it
#   .\tools\install-local.ps1 -Zip <path>     installs a zip you already have (e.g. from a release)
#
# Where it installs: %LOCALAPPDATA%\rustyfiles-addons (an installed rustyfiles), or
# $RUSTYFILES_CONFIG_DIR\addons when that variable is set (a test/portable copy keeps its add-ons inside).
#
# To SEE the card in Settings > Add-ons before the entry is listed in rustyfiles, point a test copy at
# the local list (the generated dist\addons.local.json), with its own empty data folder:
#   $env:RUSTYFILES_ADDONS_MANIFEST = (Resolve-Path dist\addons.local.json).Path
#   $env:RUSTYFILES_CONFIG_DIR = <an empty folder>
#   $env:RUSTYFILES_MULTI_INSTANCE = 1
#   ...then run this script again (it will install into that folder) and start rustyfiles.
param([string]$Zip)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

if (-not $Zip) {
    & "$root\package.ps1"
    $Zip = Get-ChildItem "$root\dist\rf-git-dock-*-x64.zip" | Select-Object -First 1 -ExpandProperty FullName
    if (-not $Zip) { throw 'no zip in dist\ after packaging' }
}
$Zip = (Resolve-Path $Zip).Path
if ($Zip -match 'rf-git-dock-(.+?)-x64\.zip$') { $version = $Matches[1] }
else { $version = [regex]::Match([IO.File]::ReadAllText("$root\Cargo.toml"), '(?m)^version = "(.+?)"').Groups[1].Value }

$addonsRoot = if ($env:RUSTYFILES_CONFIG_DIR) { Join-Path $env:RUSTYFILES_CONFIG_DIR 'addons' }
              else { Join-Path $env:LOCALAPPDATA 'rustyfiles-addons' }
$idDir = Join-Path $addonsRoot 'rf-git-dock'
$target = Join-Path $idDir $version
New-Item -ItemType Directory -Force $idDir | Out-Null
if (Test-Path $target) { Remove-Item -Recurse -Force $target }
Expand-Archive -Force -Path $Zip -DestinationPath $target
if (-not (Test-Path (Join-Path $target 'rf-git-dock.exe'))) { throw "rf-git-dock.exe is not at the top of $Zip" }
[IO.File]::WriteAllText((Join-Path $idDir 'installed.json'), "{`n  ""version"": ""$version"",`n  ""exe"": ""rf-git-dock.exe""`n}`n")

# The steady `current` junction rustyfiles keeps pointing at the installed version (best effort).
$current = Join-Path $idDir 'current'
if (-not (Test-Path $current)) {
    cmd /c mklink /J $current $target 2>$null | Out-Null
}

Write-Host "Installed rf-git-dock $version to $target"
Write-Host "Start it:  & `"$target\rf-git-dock.exe`""
Write-Host "rustyfiles writes look.json next to the add-ons folder ($addonsRoot\look.json); the add-on follows it while running."
Write-Host 'Before the add-on is listed, its Settings card needs a test list: see the comment at the top of this script.'
