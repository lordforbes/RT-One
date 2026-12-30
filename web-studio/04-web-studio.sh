#!/bin/bash
# Phase 4: install the web studio next to RT One. Run after deploy/linux-server phases 0 to 3.
# Safe to run again, for example to update it.
set -euo pipefail
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
[ -f /etc/rtone/web.key ] || { echo "Run deploy/linux-server/02-services.sh first." >&2; exit 1; }
command -v python3 >/dev/null || apt-get install -y --no-install-recommends python3

rm -rf /opt/rtone-studio.new
install -d -m 755 /opt/rtone-studio.new/static
install -m 644 server.py /opt/rtone-studio.new/
install -m 644 static/* /opt/rtone-studio.new/static/
rm -rf /opt/rtone-studio
mv /opt/rtone-studio.new /opt/rtone-studio
install -m 644 rtone-studio.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable rtone-studio
systemctl restart rtone-studio

port=8443
if [ -f /etc/rtone/studio.env ]; then port=$(sed -n 's/^STUDIO_PORT=//p' /etc/rtone/studio.env); port=${port:-8443}; fi
for _ in $(seq 20); do curl -ksf -o /dev/null "https://localhost:$port/" && break; sleep 0.5; done
curl -ksf -o /dev/null "https://localhost:$port/" || { echo "It did not start: journalctl -u rtone-studio -n 50" >&2; exit 1; }
echo "ok    web studio is running"
ping=$(curl -ksf -m 5 "https://localhost:$port/api/ping" || true)
if [[ $ping == *"RT One"* ]]; then
  echo "ok    connected to RT One"
else
  echo "TODO  RT One's remote control server is off."
  echo "      In RT One: Configuration > Remote control. Generate a token, enable the server, add a user."
fi
for ip in $(hostname -I); do case $ip in *:*) ;; *) echo "Open  https://$ip:$port" ;; esac; done
