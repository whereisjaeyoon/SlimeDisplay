$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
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

$VddVersion = "26.12.3"
$VddZipUrl = "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/$VddVersion/VirtualDisplayDriver-x64.Driver.Only.zip"
$VddZipSha256 = "9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066"
$DistVdd = Join-Path $DistWin "vdd"
$RequiredVddFiles = @("MttVDD.cat", "MttVDD.dll", "MttVDD.inf")
$HasBundledVdd = ($RequiredVddFiles | Where-Object { -not (Test-Path (Join-Path $DistVdd $_)) }).Count -eq 0

if (-not $HasBundledVdd) {
    $TempVddDir = Join-Path $DistInst "_vdd_tmp"
    $TempVddZip = Join-Path $TempVddDir "VirtualDisplayDriver-x64.Driver.Only.zip"
    if (Test-Path $TempVddDir) { Remove-Item $TempVddDir -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $TempVddDir, $DistVdd | Out-Null

    Write-Host "Downloading Virtual Display Driver $VddVersion..."
    Invoke-WebRequest -Uri $VddZipUrl -OutFile $TempVddZip
    $ActualHash = (Get-FileHash $TempVddZip -Algorithm SHA256).Hash.ToUpperInvariant()
    if ($ActualHash -ne $VddZipSha256) {
        throw "VDD archive SHA256 mismatch: expected $VddZipSha256, got $ActualHash"
    }

    Expand-Archive -Path $TempVddZip -DestinationPath $TempVddDir -Force
    foreach ($file in $RequiredVddFiles) {
        Copy-Item (Join-Path $TempVddDir $file) (Join-Path $DistVdd $file) -Force
    }
    Remove-Item $TempVddDir -Recurse -Force
}

Copy-Item (Join-Path $PSScriptRoot "THIRD_PARTY_NOTICES.txt") (Join-Path $DistWin "THIRD_PARTY_NOTICES.txt") -Force
Copy-Item (Join-Path $PSScriptRoot "vdd_settings.xml") (Join-Path $DistWin "vdd_settings.xml") -Force

$ZipPath = Join-Path $DistInst "SlimeDisplay-windows-x64.zip"
if (Test-Path $ZipPath) { Remove-Item $ZipPath -Force }
Compress-Archive -Path "$DistWin\slime-display-starter.exe", "$DistWin\slime-display-server.exe", "$DistWin\SlimeDisplay-windows-core.dll", "$DistWin\vdd_settings.xml", "$DistWin\THIRD_PARTY_NOTICES.txt", "$DistVdd" -DestinationPath $ZipPath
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
