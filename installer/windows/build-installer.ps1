$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $RepoRoot

$DistWin = Join-Path $RepoRoot "dist\windows"
$DistInst = Join-Path $RepoRoot "dist\installer"
New-Item -ItemType Directory -Force -Path $DistWin, $DistInst | Out-Null

$CoreDll = Join-Path $RepoRoot "SlimeDisplay-windows-core\x64\Release\SlimeDisplay-windows-core.dll"
$CoreLib = Join-Path $RepoRoot "SlimeDisplay-windows-core\x64\Release\SlimeDisplay-windows-core.lib"
$CompatLib = Join-Path $RepoRoot "SlimeDisplay-windows-core\x64\Release\SlimeDisplay.lib"

if (-not (Test-Path $CoreDll) -or -not (Test-Path $CoreLib)) {
    throw "Build SlimeDisplay-windows-core (Release | x64) first."
}
Copy-Item $CoreLib $CompatLib -Force
Copy-Item $CoreDll (Join-Path $DistWin "SlimeDisplay-windows-core.dll") -Force

$env:SLIMEDISPLAY_LIB_DIR = Split-Path $CoreDll -Parent
cargo build --manifest-path SlimeDisplay-server\Cargo.toml --release --features native
Copy-Item "SlimeDisplay-server\target\release\slime-display-server.exe" (Join-Path $DistWin "slime-display-server.exe") -Force

cargo build --manifest-path SlimeDisplay-starter\Cargo.toml --release
Copy-Item "SlimeDisplay-starter\target\release\slime-display-starter.exe" (Join-Path $DistWin "slime-display-starter.exe") -Force

$ZipPath = Join-Path $DistInst "SlimeDisplay-windows-x64.zip"
if (Test-Path $ZipPath) { Remove-Item $ZipPath -Force }
Compress-Archive -Path "$DistWin\slime-display-starter.exe", "$DistWin\slime-display-server.exe", "$DistWin\SlimeDisplay-windows-core.dll", "$PSScriptRoot\vdd_settings.xml" -DestinationPath $ZipPath
Write-Host "Created portable ZIP: $ZipPath"

$Iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles}\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if ($Iscc) {
    & $Iscc (Join-Path $PSScriptRoot "SlimeDisplay.iss")
    Write-Host "Created Windows installer in $DistInst"
} else {
    Write-Warning "Inno Setup 6 (ISCC.exe) not found; skipped .exe installer compilation."
}
