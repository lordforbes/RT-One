#!/bin/bash
# Phase 3: check that everything is running. Changes nothing.
set -uo pipefail
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
[ -f /etc/rtone/env ] || { echo "Run ./02-services.sh first." >&2; exit 1; }
RTONE_PORT=6080
set -a; . /etc/rtone/env; set +a
fail=0
check() { if [ "$2" = 0 ]; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }
as_rtone() { setpriv --reuid=rtone --regid=rtone --init-groups env HOME=/home/rtone "$@"; }

for u in rtone-display rtone-audio rtone-bus rtone-wm rtone rtone-web; do
  systemctl is-active -q "$u"; check "service $u" $?
done

# The window can take a few seconds to appear after a start.
found=1
for _ in $(seq 20); do
  if as_rtone xwininfo -root -tree 2>/dev/null | grep -q '"rt-one"'; then found=0; break; fi
  sleep 1
done
check "RT One window on the virtual screen" $found
as_rtone pactl list short sinks 2>/dev/null | grep -q rtone_out; check "virtual sound output" $?
as_rtone pactl list short sink-inputs 2>/dev/null | grep -q .; check "RT One connected to the sound output" $?
curl -ksf -o /dev/null "https://localhost:$RTONE_PORT/vnc.html"; check "browser page on port $RTONE_PORT" $?

case $(passwd -S rtone | awk '{print $2}') in
  P) echo "ok    password set for rtone" ;;
  *) echo "TODO  no password yet, so nobody can sign in: passwd rtone" ;;
esac
echo
for ip in $(hostname -I); do case $ip in *:*) ;; *) echo "Open  https://$ip:$RTONE_PORT/vnc.html" ;; esac; done
[ "$fail" = 0 ] || echo "Logs: journalctl -u 'rtone*' -n 100"
exit $fail
