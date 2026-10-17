$ErrorActionPreference = 'Stop'
$base = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.supercode-host'
$pointer = Join-Path $base 'runtime-path'
$hostPort = if ($env:SUPERCODE_HOST_PORT) { [int] $env:SUPERCODE_HOST_PORT } else { 3774 }

if (-not (Test-Path -LiteralPath $pointer) -or $env:SUPERCODE_HOST_FORCE_UPGRADE -eq '1') {
  throw 'Automatic host installation and updates are unavailable in this Supercode GUI release. Set up a compatible host manually before connecting.'
}

$runtime = [IO.File]::ReadAllText($pointer).Trim()
$node = Join-Path $runtime 'node.exe'
$entry = Join-Path $runtime 'host.mjs'
& $node $entry service install --port $hostPort | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Host service setup failed. Check the error above and sign in to the Windows desktop as the SSH user.' }
& $node $entry connection-info
if ($LASTEXITCODE -ne 0) { throw 'The host did not report a connection.' }
