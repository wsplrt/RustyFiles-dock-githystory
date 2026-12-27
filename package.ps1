# Builds the add-on zip and its entry for rustyfiles' add-on list, in dist\.
#   .\package.ps1                              for a try on this PC: dist\addons.local.json points at the zip on the disk
#   .\package.ps1 -Repo owner/name             as the release workflow does: entry fragment points at that repo's release
#   .\package.ps1 -Arch arm64 -SkipBuild       packs the aarch64 exe cargo already built (the workflow builds first)
# The zip layout is rustyfiles' add-on package (docs/addons.md there): rf-git-dock.exe at the top,
# README.md and LICENSE beside it; rustyfiles unpacks it into <add-ons>\rf-git-dock\<version>\.
param(
    [string]$Repo,
    [ValidateSet('x64', 'arm64')][string]$Arch = 'x64',
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$cargo = "$env:USERPROFILE\.cargo\bin"
if (Test-Path $cargo) { $env:PATH = "$cargo;$env:PATH" }

$target = if ($Arch -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { $null }
$exeBuilt = if ($target) { "$root\target\$target\fast\rf-git-dock.exe" } else { "$root\target\fast\rf-git-dock.exe" }

if (-not $SkipBuild) {
    if (-not (Test-Path "$root\Cargo.lock")) { cargo generate-lockfile --manifest-path "$root\Cargo.toml" }
    # The crates' folder is named in the program's error texts: not with the name of whoever builds it.
    $env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
    $ErrorActionPreference = 'Continue'   # cargo writes its progress to stderr
    if ($target) {
        cargo build --profile fast --locked --target $target -p rf-git-app --manifest-path "$root\Cargo.toml"
    } else {
        cargo build --profile fast --locked -p rf-git-app --manifest-path "$root\Cargo.toml"
    }
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    $ErrorActionPreference = 'Stop'
}
if (-not (Test-Path $exeBuilt)) { throw "built exe is missing: $exeBuilt (build first or drop -SkipBuild)" }

$version = [regex]::Match([IO.File]::ReadAllText("$root\Cargo.toml"), '(?m)^version = "(.+?)"').Groups[1].Value
$dist = "$root\dist"
$stage = "$dist\stage-$Arch"
New-Item -ItemType Directory -Force $stage | Out-Null
$exe = "$stage\rf-git-dock.exe"
Copy-Item -Force $exeBuilt $exe

# The icon goes in afterwards, with Windows' own functions (the MSVC toolchain has no resource compiler step here).
$ico = "$root\assets\rf-git-dock.ico"
if (Test-Path $ico) {
    try {
        Add-Type -TypeDefinition @'
using System; using System.ComponentModel; using System.IO; using System.Runtime.InteropServices;
public static class Icon {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr BeginUpdateResource(string f, bool delete);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool UpdateResource(IntPtr h, IntPtr type, IntPtr name, ushort lang, byte[] data, int len);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool EndUpdateResource(IntPtr h, bool discard);
    static void Check(bool ok) { if (!ok) throw new Win32Exception(); }
    public static void Put(string exe, string ico) {
        byte[] b = File.ReadAllBytes(ico);
        int n = BitConverter.ToUInt16(b, 4);
        var group = new MemoryStream();
        group.Write(b, 0, 6);
        IntPtr h = BeginUpdateResource(exe, false);
        Check(h != IntPtr.Zero);
        for (int i = 0; i < n; i++) {
            int e = 6 + 16 * i, len = BitConverter.ToInt32(b, e + 8), at = BitConverter.ToInt32(b, e + 12);
            var picture = new byte[len];
            Array.Copy(b, at, picture, 0, len);
            Check(UpdateResource(h, (IntPtr)3, (IntPtr)(i + 1), 0, picture, len));
            group.Write(b, e, 12);
            group.Write(BitConverter.GetBytes((ushort)(i + 1)), 0, 2);
        }
        Check(UpdateResource(h, (IntPtr)14, (IntPtr)1, 0, group.ToArray(), (int)group.Length));
        Check(EndUpdateResource(h, false));
    }
}
'@
        [Icon]::Put($exe, $ico)
    } catch {
        Write-Warning "icon was not embedded into the exe: $_"
    }
}

$zip = "$dist\rf-git-dock-$version-$Arch.zip"
Compress-Archive -Force -DestinationPath $zip -Path $exe, "$root\README.md", "$root\LICENSE"
Copy-Item -Force "$root\assets\rf-git-dock-256.png" $dist

$text = [IO.File]::ReadAllText("$root\addon.json") | ConvertFrom-Json
$release = "https://github.com/$Repo/releases/download/v$version"
$file = [ordered]@{
    url = if ($Repo) { "$release/rf-git-dock-$version-$Arch.zip" } else { $zip }
    sha256 = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    size = (Get-Item $zip).Length
}
$addon = [ordered]@{
    id = 'rf-git-dock'; name = 'RF Git Dock'; version = $version; license = 'MIT'; by = 'community'
    author = if ($Repo) { $Repo.Split('/')[0] } else { 'local' }
    experimental = $true
    source = if ($Repo) { "https://github.com/$Repo" } else { '' }
    files = [ordered]@{ $Arch = $file }
    uninstall = '--uninstall'
}
if ($Repo) { $addon.icon = "$release/rf-git-dock-256.png" }
$addon.summary = $text.summary; $addon.description = $text.description; $addon.usage = $text.usage
if ($text.locales) { $addon.locales = $text.locales }
if ($Repo) {
    # One arch per fragment; the release workflow merges them into addons-entry.json.
    [IO.File]::WriteAllText("$dist\addons-entry-$Arch.json", ($addon | ConvertTo-Json -Depth 6))
} else {
    [IO.File]::WriteAllText("$dist\addons.local.json", (@{ addons = @($addon) } | ConvertTo-Json -Depth 6))
}
Get-ChildItem $dist -File | Select-Object Name, Length
