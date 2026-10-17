set -eu
umask 077
ENTRY="$HOME/.supercode-host/bin/supercode-host"
FORCE_UPGRADE=${SUPERCODE_HOST_FORCE_UPGRADE:-0}
HOST_PORT=${SUPERCODE_HOST_PORT:-3774}

if [ ! -x "$ENTRY" ] || [ "$FORCE_UPGRADE" = 1 ]; then
  echo 'Automatic host installation and updates are unavailable in this Supercode GUI release. Set up a compatible host manually before connecting.' >&2
  exit 1
fi

"$ENTRY" service install --port "$HOST_PORT" >/dev/null
"$ENTRY" connection-info
