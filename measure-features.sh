#!/usr/bin/env bash
# Measures what each feature list costs on a board on USB (docs/features.md):
# builds and flashes it with the settings erased, waits for it on the home
# network, keeps it busy like an open panel for a while, then reads
# /api/system: the image size and the lowest free heap since start.
#
#   ./measure-features.sh -p /dev/ttyUSB0 "" mqtt remote "telegram,remote"
#
# Needs, in the environment:
#   WIFI_SSID WIFI_PASSWORD   the network the board joins
#   MAC                       the board's MAC, to find its address (aa:bb:…)
# and, for the features that need them:
#   MQTT_HOST [MQTT_PORT]     a broker for `mqtt`
#   BMS_ADDRESS               a Bluetooth LE device to keep connected for a BMS driver
#   BOT_TOKEN BOT_CHAT_ID     a bot and chat for `telegram`
#   REMOTE_SERVER             the support server for `remote`
#   SECONDS_BUSY              how long each run is kept busy (default 180)
# Prints one line a list: features, image bytes, lowest free heap bytes,
# free heap at the end; also appended to measure-features.tsv.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
PORT=/dev/ttyUSB0
if [[ ${1:-} == -p ]]; then PORT="$2"; shift 2; fi
: "${WIFI_SSID:?}" "${WIFI_PASSWORD:?}" "${MAC:?}"
BUSY="${SECONDS_BUSY:-180}"
OUT="$ROOT/measure-features.tsv"

# The board's address on the network, from its MAC: a ping sweep fills the
# neighbour table.
find_board() {
  local subnet
  subnet="$(ip -4 route get 1.1.1.1 | awk '{for(i=1;i<=NF;i++) if($i=="src") print $(i+1)}' | cut -d. -f1-3)"
  for _ in {1..30}; do
    for i in $(seq 2 254); do (ping -c1 -W1 "$subnet.$i" >/dev/null 2>&1 &); done
    sleep 5
    local ip
    ip="$(ip neigh | grep -i "$MAC" | grep -v FAILED | awk '{print $1}' | head -1)"
    if [[ -n $ip ]] && curl -sf -m 3 "http://$ip/api/state" >/dev/null; then
      echo "$ip"
      return 0
    fi
  done
  return 1
}

for list in "$@"; do
  has() { [[ ",$list," == *",$1,"* ]]; }
  vars=(FEATURES="$list" WIFI_SSID="$WIFI_SSID" WIFI_PASSWORD="$WIFI_PASSWORD")
  if has mqtt; then vars+=(MQTT_ENABLED=1 MQTT_HOST="${MQTT_HOST:?}" MQTT_PORT="${MQTT_PORT:-1883}"); fi
  if has bms-jk; then vars+=(BMS_ADDRESS="${BMS_ADDRESS:?}"); fi
  if has telegram && [[ -n ${BOT_TOKEN:-} ]]; then vars+=(BOT_TOKEN="$BOT_TOKEN" BOT_CHAT_ID="${BOT_CHAT_ID:?}"); fi
  if has remote; then vars+=(REMOTE_SERVER="${REMOTE_SERVER:?}"); fi
  echo "==> [$list]" >&2
  # Only the list's own variables: the build refuses one of a feature it has not.
  env -u REMOTE_SERVER -u MQTT_HOST -u MQTT_PORT -u BMS_ADDRESS -u BOT_TOKEN -u BOT_CHAT_ID \
    "${vars[@]}" "$ROOT/flash.sh" -p "$PORT" --reset --no-monitor >&2
  ip="$(find_board)" || { echo "[$list]: the board did not come up" >&2; exit 1; }
  echo "    at $ip, busy for $BUSY s" >&2
  end=$((SECONDS + BUSY))
  while ((SECONDS < end)); do
    curl -sf -m 3 "http://$ip/api/state" >/dev/null || true
    sleep 2
  done
  system="$(curl -sf -m 5 "http://$ip/api/system")"
  line="$(python3 -c '
import json, sys
s = json.loads(sys.argv[2])
crash = " CRASHED" if s.get("last_crash") else ""
cells = [sys.argv[1] or "-", s["flash"]["app"], s["ram"]["free_min"], s["ram"]["free"]]
print("\t".join(map(str, cells)) + crash)
' "$list" "$system")"
  echo "$line"
  echo "$line" >> "$OUT"
done
