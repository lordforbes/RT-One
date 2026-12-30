#!/bin/bash
# Remove the services and RT One. The rtone account and its data are kept.
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
for u in rtone-web rtone rtone-wm rtone-bus rtone-audio rtone-display; do
  systemctl disable --now "$u" 2>/dev/null || true
  rm -f "/etc/systemd/system/$u.service"
done
systemctl daemon-reload
rm -rf /etc/rtone /run/rtone
rm -f /etc/tmpfiles.d/rtone.conf /etc/pam.d/rtone-vnc
if grep -qs 'RT One virtual output' /etc/asound.conf; then rm -f /etc/asound.conf; fi
if [ -f /etc/asound.conf.before-rtone ]; then mv /etc/asound.conf.before-rtone /etc/asound.conf; fi
apt-get remove -y rt-one
echo "Removed. Your data is still in /home/rtone/.local/share/rt-one"
