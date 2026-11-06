#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($arch -ne 'X64') {
  Write-Error "plasma installs on Windows x64; this host is $arch. macOS and Linux use ./install.sh."
  exit 1
}
if (-not (Get-Command bun -ErrorAction SilentlyContinue)) {
  Write-Error 'bun is required: https://bun.sh'
  exit 1
}
$want = (Get-Content package.json -Raw | ConvertFrom-Json).packageManager -replace '^bun@', ''
$have = (& bun --version).Trim()
if ($have -ne $want) {
  Write-Error "plasma needs bun $want (found $have); its lockfile patches fail on other versions. Install it with: powershell -c `"& { `$(irm bun.sh/install.ps1) } -Version $want`""
  exit 1
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
  Write-Error 'cargo is required to build plasma-tui: https://rustup.rs'
  exit 1
}

function Invoke-Native([string[]] $cmd) {
  & $cmd[0] $cmd[1..($cmd.Length - 1)]
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Invoke-Native @('bun', 'install', '--frozen-lockfile')
Invoke-Native @('bun', 'run', 'fix:dependencies')
Invoke-Native @('bun', 'run', 'build')
Invoke-Native @('bun', 'run', 'link')

$bin = if ($env:PLASMA_BIN_DIR) { $env:PLASMA_BIN_DIR } else { Join-Path $HOME '.local\bin' }
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$entries = if ($userPath) { $userPath -split ';' | Where-Object { $_ } } else { @() }
Write-Host ''
Write-Host 'Built packages\cli\dist\plasma.exe and its client packages\cli\dist\plasma-tui.exe'
if ($entries -notcontains $bin) {
  [Environment]::SetEnvironmentVariable('Path', (@($bin) + $entries) -join ';', 'User')
  Write-Host "Added $bin to your user PATH; open a new terminal to pick it up."
}
if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }
Write-Host "Uninstall with: Set-Location '$PSScriptRoot'; bun run unlink"
Write-Host "  and remove $bin from your user PATH if nothing else lives there."
