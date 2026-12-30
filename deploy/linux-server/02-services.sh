#!/bin/bash
# Phase 2: run RT One as a service that starts with the machine. Safe to run again;
# an existing /etc/rtone/env and certificate are kept.
set -euo pipefail
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
id rtone >/dev/null 2>&1 || { echo "Run ./01-install.sh first." >&2; exit 1; }

install -d -m 750 -o root -g rtone /etc/rtone
[ -f /etc/rtone/env ] || install -m 640 -o root -g rtone env.example /etc/rtone/env

# Self-signed certificate for the browser page. Replace both files to use your own.
if [ ! -f /etc/rtone/web.key ]; then
  names="DNS:$(hostname)"
  for ip in $(hostname -I); do names="$names,IP:$ip"; done
  (umask 077; openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=$(hostname)" \
    -addext "subjectAltName=$names" -keyout /etc/rtone/web.key -out /etc/rtone/web.crt 2>/dev/null)
  chown root:rtone /etc/rtone/web.key /etc/rtone/web.crt
  chmod 640 /etc/rtone/web.key /etc/rtone/web.crt
fi

# Folder for the sockets, sound sent to the virtual output, login checked against the Linux account.
echo 'd /run/rtone 0700 rtone rtone -' > /etc/tmpfiles.d/rtone.conf
systemd-tmpfiles --create /etc/tmpfiles.d/rtone.conf
printf '@include common-auth\n@include common-account\n' > /etc/pam.d/rtone-vnc
if [ -f /etc/asound.conf ] && ! grep -q 'RT One virtual output' /etc/asound.conf; then
  cp -n /etc/asound.conf /etc/asound.conf.before-rtone
fi
cat > /etc/asound.conf <<'E'
pcm.!default { type pulse hint { show on description "RT One virtual output" } }
ctl.!default { type pulse }
E

install -m 644 systemd/*.service /etc/systemd/system/
systemctl daemon-reload
units="rtone-display rtone-audio rtone-bus rtone-wm rtone rtone-web"
# shellcheck disable=SC2086
systemctl enable $units
# shellcheck disable=SC2086
systemctl restart $units
echo "Phase 2 done. Next: passwd rtone, then ./03-verify.sh"
