# Installs CodeCraft for this user, without admin rights: builds a release (or takes -Exe), copies it to
# %LOCALAPPDATA%\Programs\CodeCraft, and adds it to the Start menu and to the installed apps of Windows.
# Run it again to update, also while CodeCraft is open: the new one starts the next time.
# -Uninstall takes all of that away again. The settings in %APPDATA%\CodeCraft stay.
param([string]$Exe, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$folder = Join-Path $env:LOCALAPPDATA 'Programs\CodeCraft'
$target = Join-Path $folder 'codecraft.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'CodeCraft.lnk'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeCraft'

if ($Uninstall) {
    if (Get-Process codecraft -ErrorAction Ignore | Where-Object Path -eq $target) {
        Write-Host 'Close CodeCraft first.'
        exit 1
    }
    foreach ($path in $link, $key) { if (Test-Path $path) { Remove-Item $path -Recurse -Force } }
    # Only its own files, in case someone put others there.
    Get-ChildItem $folder -ErrorAction Ignore | Where-Object Name -match '^(codecraft(\.old-\d+)?\.exe|install\.ps1)$' | Remove-Item -Force
    if ((Test-Path $folder) -and -not (Get-ChildItem $folder -Force)) { Remove-Item $folder -Force }
    Write-Host 'CodeCraft is uninstalled. Your settings are still in %APPDATA%\CodeCraft.'
    exit 0
}

if (-not $Exe) {
    $root = Split-Path $PSScriptRoot
    if (-not (Test-Path (Join-Path $root 'Cargo.toml'))) { throw 'Give the exe to install with -Exe.' }
    # Cargo looks for the build settings in the current folder.
    Push-Location $root
    try { cargo build --release -p codecraft } finally { Pop-Location }
    if ($LASTEXITCODE) { throw 'The build failed, so nothing was installed.' }
    $builds = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $Exe = Join-Path $builds 'release\codecraft.exe'
}
New-Item -ItemType Directory -Force $folder | Out-Null
$new = Join-Path $folder 'codecraft.new.exe'
Copy-Item $Exe $new -Force
# A running exe can't be replaced, but it can be renamed. Those from before that no longer run go away.
Get-ChildItem $folder -Filter 'codecraft.old-*.exe' | ForEach-Object { try { Remove-Item $_.FullName -Force } catch {} }
if (Test-Path $target) { Rename-Item $target "codecraft.old-$(Get-Date -Format yyyyMMddHHmmss).exe" }
Rename-Item $new 'codecraft.exe'
if (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{7B0E2C52-6E0B-4B7C-9C1D-2F0A5C0DEC4A}_is1') {
    # Installed with the setup file, which did the rest.
    Write-Host 'CodeCraft is updated. Start it again to use the new one.'
    exit 0
}
$script = Join-Path $folder 'install.ps1'
if ($PSCommandPath -ne $script) { Copy-Item $PSCommandPath $script -Force }

$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$shortcut.TargetPath = $target
$shortcut.WorkingDirectory = $folder
$shortcut.Description = 'CodeCraft'
$shortcut.Save()

New-Item $key -Force | Out-Null
$facts = @{
    DisplayName = 'CodeCraft'
    DisplayVersion = (Get-Item $target).VersionInfo.ProductVersion
    DisplayIcon = $target
    Publisher = 'CodeCraft'
    InstallLocation = $folder
    UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$script`" -Uninstall"
}
foreach ($name in $facts.Keys) { Set-ItemProperty $key $name $facts[$name] }
foreach ($name in 'NoModify', 'NoRepair') { Set-ItemProperty $key $name 1 -Type DWord }
Set-ItemProperty $key 'EstimatedSize' ([int]((Get-Item $target).Length / 1KB)) -Type DWord
Write-Host "CodeCraft is installed. Start it from the Start menu."
