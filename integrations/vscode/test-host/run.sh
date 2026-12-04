#!/bin/bash
set -eu
umask 077
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(dirname "$here")
cli=${VSCODE_CLI:-'/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code'}
[[ -x "$cli" ]] || { echo "VS Code CLI not executable: $cli" >&2; exit 1; }
run=$(mktemp -d /tmp/plasma-host.XXXXXXXX)
run=$(cd "$run" && pwd -P)
mkdir -p "$run"/{data/User,home,tmp,extensions,workspace}
cp "$here/fake-plasma.py" "$run/plasma"
chmod 700 "$run/plasma"
cat > "$run/data/User/settings.json" <<JSON
{
  "plasmaPair.executable": "$run/plasma",
  "plasmaPair.models": ["smoke-only"],
  "files.autoSave": "off",
  "files.hotExit": "off",
  "extensions.autoUpdate": false,
  "telemetry.telemetryLevel": "off",
  "workbench.startupEditor": "none"
}
JSON
printf 'disk value\n' > "$run/workspace/source.txt"
printf 'setup\nexpected value\ncomparison\nteardown\n' > "$run/workspace/example.test.txt"
isolated=(env -i HOME="$run/home" TMPDIR="$run/tmp/" PATH=/usr/bin:/bin:/usr/sbin:/sbin
  LANG=en_US.UTF-8 SHELL=/bin/sh VSCODE_SKIP_RESOLVING_SHELL_ENVIRONMENT=1 PLASMA_TEST_RUN="$run")
"${isolated[@]}" "$cli" --user-data-dir="$run/data" --extensions-dir="$run/extensions" --version | tee "$run/version"
status=0
"${isolated[@]}" "$cli" --new-window --verbose --disable-extensions --disable-workspace-trust \
  --use-inmemory-secretstorage --disable-telemetry --disable-updates --disable-crash-reporter \
  --skip-add-to-recently-opened --user-data-dir="$run/data" --extensions-dir="$run/extensions" \
  --shared-data-dir="$run/shared" --extensionDevelopmentPath="$root" \
  --extensionTestsPath="$here/smoke.js" "$run/workspace" > "$run/cli.log" 2>&1 || status=$?
if [[ $status != 0 || ! -f "$run/pass" ]]; then
  tail -40 "$run/cli.log" >&2
  [[ ! -f "$run/failure" ]] || cat "$run/failure" >&2
  echo "Smoke failed; isolated logs: $run" >&2
  exit 1
fi
cat "$run/pass"
echo "Isolated logs: $run"
