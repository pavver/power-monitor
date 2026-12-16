#!/usr/bin/env bash
# Builds the firmware and flashes it to the ESP32, then opens the serial monitor.
#
#   ./flash.sh                 test, build, flash, monitor (port auto-detected)
#   ./flash.sh -p /dev/ttyUSB0 use this serial port
#   ./flash.sh --reset         also erase saved settings (Wi-Fi, bot, texts)
#   ./flash.sh --no-monitor    do not open the monitor after flashing
#   ./flash.sh --image         only build the images: power-monitor.bin for the web
#                              OTA update, power-monitor-full.bin for a first flash at 0x0
#   REMOTE_SERVER=https://…, DIVIDER_TOP_OHM=… DIVIDER_BOTTOM_OHM=…, MAINS2=1 (input 2 watched by default),
#   PACK_CHEMISTRY=lifepo4 PACK_CELLS=16 (the pack without a BMS)
#                              defaults built in for new devices (see README)
#   WIFI_SSID WIFI_PASSWORD BOT_TOKEN BOT_CHAT_ID BOT_THREAD_ID PAGE_PASSWORD TIME_ZONE
#   MQTT_ENABLED MQTT_HOST MQTT_PORT MQTT_USER MQTT_PASSWORD
#                              settings built in until the owner saves their own (see README)
#   FEATURES=telegram,mqtt,remote,bms-jk
#                              what the image has (docs/features.md); unset: all of them
#   ./flash.sh --device ID     build with that device's values from the support server
#                              (POWER_MONITOR_SERVER, default https://iot.pavver.net; token in
#                              POWER_MONITOR_BUILD_TOKEN or ~/.config/power-monitor/build-token)
#   ./flash.sh --device ID --send
#                              build it and send it to that device through remote support
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
PORT_ARGS=()
ERASE="otadata" # boot the freshly flashed ota_0 even after an OTA update
MONITOR=(--monitor)
IMAGE_ONLY=0
SEND=0
DEVICE=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    -p|--port) PORT_ARGS=(--port "$2"); shift 2 ;;
    --reset) ERASE="otadata,nvs"; shift ;;
    --no-monitor) MONITOR=(); shift ;;
    --image) IMAGE_ONLY=1; shift ;;
    --device) DEVICE="$2"; shift 2 ;;
    --send) SEND=1; IMAGE_ONLY=1; shift ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "Невідомий параметр: $1 (див. --help)" >&2; exit 1 ;;
  esac
done

[[ $SEND == 0 || -n $DEVICE ]] || { echo "--send потребує --device ID" >&2; exit 1; }

# The device's build from the support server: only the known variables,
# exported for the firmware's build script, which checks their values.
if [[ -n $DEVICE ]]; then
  SERVER="${POWER_MONITOR_SERVER:-https://iot.pavver.net}"
  TOKEN="${POWER_MONITOR_BUILD_TOKEN:-$(cat "$HOME/.config/power-monitor/build-token" 2>/dev/null || true)}"
  [[ -n $TOKEN ]] || { echo "Немає токена збірки: POWER_MONITOR_BUILD_TOKEN або ~/.config/power-monitor/build-token" >&2; exit 1; }
  BUILD="$(curl -fsS -H "Authorization: Bearer $TOKEN" "$SERVER/build/$DEVICE")" \
    || { echo "Сервер не дав збірку пристрою $DEVICE" >&2; exit 1; }
  BOARD=(FEATURES REMOTE_SERVER DEVICE_ID DEVICE_SECRET DIVIDER_TOP_OHM DIVIDER_BOTTOM_OHM MAINS2 PIN_MAINS1 PIN_MAINS2 PIN_BATTERY PACK_CHEMISTRY PACK_CELLS)
  PRESET=(WIFI_SSID WIFI_PASSWORD BOT_TOKEN BOT_CHAT_ID BOT_THREAD_ID PAGE_PASSWORD TIME_ZONE
          MQTT_ENABLED MQTT_HOST MQTT_PORT MQTT_USER MQTT_PASSWORD BMS_ADDRESS BMS_NAME)
  unset "${BOARD[@]}" "${PRESET[@]}"
  while IFS='=' read -r name value; do
    case "$name" in
      "") ;;
      *) [[ " ${BOARD[*]} ${PRESET[*]} " == *" $name "* ]] || { echo "Невідома змінна збірки: $name" >&2; exit 1; }
         export "$name=$value" ;;
    esac
  done <<< "$BUILD"
  echo "==> Збірка пристрою $DEVICE: $(cut -d= -f1 <<< "$BUILD" | grep -vE '^(DEVICE_SECRET|WIFI_PASSWORD|BOT_TOKEN|PAGE_PASSWORD|MQTT_PASSWORD)$' | tr '\n' ' ')"
fi

export PATH="$HOME/.cargo/bin:$PATH"
if [[ ! -f "$HOME/export-esp.sh" ]]; then
  echo "Немає ~/export-esp.sh — встановіть тулчейн: cargo install espup && espup install" >&2
  exit 1
fi
# shellcheck source=/dev/null
source "$HOME/export-esp.sh"
for tool in espflash ldproxy; do
  command -v "$tool" >/dev/null || { echo "Немає $tool — cargo install $tool --locked" >&2; exit 1; }
done

echo "==> Без локальних шляхів"
"$ROOT/check-paths.sh"

echo "==> Operator UI на сторінці збігається з дизайн-системою (ui-bundle)"
(cd "$ROOT/ui-bundle" && cargo test --quiet && cargo run --quiet -- --check)

echo "==> Тести логіки (power-core)"
(cd "$ROOT/power-core" && cargo test --quiet)

# The features: Cargo's, the sdkconfig fragments and the folder that
# sdkconfig builds in, all from power-core's catalog.
EXPANDED="$(cd "$ROOT/power-core" && cargo run --quiet --bin features -- ${FEATURES+"$FEATURES"})" \
  || { echo "Неможливий набір фіч: ${FEATURES-}" >&2; exit 1; }
while IFS='=' read -r name value; do
  case "$name" in
    FEATURES|CARGO_FEATURES|ESP_IDF_SDKCONFIG_DEFAULTS|CARGO_TARGET_DIR) export "$name=$value" ;;
  esac
done <<< "$EXPANDED"

echo "==> Збірка прошивки (фічі: ${FEATURES:-немає})"
(cd "$ROOT/firmware" && cargo build --release --no-default-features --features "$CARGO_FEATURES")

cd "$ROOT/firmware"
OUT="$CARGO_TARGET_DIR/xtensa-esp32-espidf/release"
ELF="$OUT/power-monitor"
echo "==> Аргументи на стеку читаються правильно (обхід помилки компілятора)"
python3 check-stack-args.py "$ELF"

if [[ $IMAGE_ONLY == 1 ]]; then
  espflash save-image --chip esp32 "$ELF" "$ROOT/power-monitor.bin"
  # Bootloader, partition table and app in one 4 MB file, settings erased:
  # what a new board needs, written at 0x0 by any flashing tool.
  espflash save-image --chip esp32 --merge --flash-size 4mb \
    --bootloader "$OUT/bootloader.bin" \
    --partition-table partitions.csv \
    "$ELF" "$ROOT/power-monitor-full.bin"
  echo "==> Готово: $ROOT/power-monitor.bin — завантажте його на панелі пристрою, розділ «Прошивка»."
  echo "    $ROOT/power-monitor-full.bin — повний образ для першої прошивки з адреси 0x0."
  [[ $SEND == 1 ]] || exit 0

  # 409: no session yet; the device opens one at its next check-in (every
  # 2 minutes while it is waited for, else hourly).
  echo "==> Надсилаю пристрою $DEVICE через віддалену підтримку"
  REPLY_FILE="$(mktemp)"
  trap 'rm -f "$REPLY_FILE"' EXIT
  for _ in {1..40}; do
    STATUS="$(curl -sS -o "$REPLY_FILE" -w '%{http_code}' -H "Authorization: Bearer $TOKEN" \
      -H 'Content-Type: application/octet-stream' --data-binary "@$ROOT/power-monitor.bin" \
      "$SERVER/build/$DEVICE/image")"
    [[ $STATUS == 409 ]] || break
    echo "    чекаю на сеанс…"
    sleep 15
  done
  cat "$REPLY_FILE"; echo
  [[ $STATUS == 200 ]] || { echo "Не надіслано: $STATUS" >&2; exit 1; }
  echo "==> Пристрій прийняв образ і перезапускається."
  exit 0
fi

echo "==> Прошивка через USB (стерти: $ERASE)"
# The bootloader built here has OTA rollback enabled; espflash's own does not.
espflash flash "${PORT_ARGS[@]}" \
  --bootloader "$OUT/bootloader.bin" \
  --partition-table partitions.csv \
  --erase-parts "$ERASE" \
  "${MONITOR[@]}" \
  "$ELF"
