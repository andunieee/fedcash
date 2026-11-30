# Build the release app and package it for Windows, in dist\: the installer (fedcash.wxs, needs WiX 3's candle and
# light in PATH) and the portable folder dist\fedcash (fedcash.exe), which the release zips.
# Usage: powershell -File packaging\windows\msi.ps1
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")
$version = $env:VERSION
if (-not $version) {
    $version = git describe --tags --abbrev=0 --match "v*" 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $version) { $version = "0.0.0" }
}
$version = $version -replace '^v', ''
cargo build --release --locked --bin fedcash
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$target = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory

New-Item -ItemType Directory -Force -Path dist\fedcash | Out-Null
Copy-Item "$target\release\fedcash.exe" dist\fedcash\fedcash.exe

$obj = Join-Path $env:TEMP "fedcash.wixobj"
candle -nologo -arch x64 "-dVersion=$version" "-dProductName=Fedcash" "-dPackage=fedcash" `
    "-dUpgradeCode=ca25a15c-2510-47f2-88e5-750ffc078028" `
    "-dAppGuid=a0d70f5e-9ace-404d-b03b-64df8ebe37c1" `
    "-dMenuGuid=ac103cb0-a2f3-454e-9ed3-1e422ce148d6" `
    "-dExe=dist\fedcash\fedcash.exe" "-dIcon=packaging\windows\fedcash.ico" `
    -out $obj packaging\windows\fedcash.wxs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
light -nologo -out "dist\fedcash-$version.msi" $obj
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
