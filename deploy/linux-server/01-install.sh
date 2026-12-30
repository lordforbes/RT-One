#!/bin/bash
# Phase 1: install RT One, a virtual screen, a virtual sound output and browser access.
#   RTONE_VERSION   version fetched by 00-fetch-package.sh (default 1.0)
set -euo pipefail
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
[ "$(dpkg --print-architecture)" = amd64 ] || { echo "RT One needs a 64-bit x86 system (amd64)." >&2; exit 1; }

deb=rtone_linux_${RTONE_VERSION:-1.0}.deb
[ -f "$deb" ] || { echo "$deb not found: run ./00-fetch-package.sh first." >&2; exit 1; }

# apt reads local packages as its own user, which can't enter /root.
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
chmod 755 "$tmp"; install -m 644 "$deb" "$tmp/"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends "$tmp/$deb" ffmpeg \
  libgl1-mesa-dri libegl1 libglx-mesa0 libxkbcommon-x11-0 \
  tigervnc-standalone-server openbox x11-utils \
  pulseaudio pulseaudio-utils libasound2-plugins \
  dbus xdg-desktop-portal xdg-desktop-portal-gtk zenity fonts-dejavu-core \
  novnc websockify openssl curl

id rtone >/dev/null 2>&1 || useradd --create-home --shell /usr/sbin/nologin rtone
echo "Phase 1 done. Next: ./02-services.sh"
