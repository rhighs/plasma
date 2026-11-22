$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error 'cargo is required: https://rustup.rs'
    exit 1
}
cargo build --release --locked -p plasma-cli -p plasma-tui
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$dst = if ($env:PLASMA_INSTALL_DIR) { $env:PLASMA_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'plasma\bin' }
New-Item -ItemType Directory -Force -Path $dst | Out-Null
# A running exe cannot be overwritten but can be renamed: move it aside, then
# put the new one in its place.
foreach ($f in 'plasma', 'plasma-tui') {
    $exe = Join-Path $dst "$f.exe"
    $new = Join-Path $dst "$f.exe.new"
    $old = Join-Path $dst "$f.exe.old"
    Copy-Item "target\release\$f.exe" $new -Force
    Remove-Item $old -Force -ErrorAction SilentlyContinue
    if (Test-Path $exe) { Move-Item $exe $old -Force }
    Move-Item $new $exe -Force
    Remove-Item $old -Force -ErrorAction SilentlyContinue
}
Write-Host "Installed plasma and plasma-tui in $dst"
$onPath = ($env:PATH -split ';') -contains $dst
if (-not $onPath) {
    Write-Host "Add $dst to PATH: [Environment]::SetEnvironmentVariable('Path', `"`$env:Path;$dst`", 'User')"
}
Write-Host "Uninstall by deleting $dst"
