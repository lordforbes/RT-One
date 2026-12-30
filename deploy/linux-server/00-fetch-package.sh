#!/bin/bash
# Phase 0: download the RT One Debian package and show what it contains. Installs nothing.
#   RTONE_VERSION   version to fetch (default 1.0)
#   RTONE_SHA256    optional: stop if the package doesn't match this checksum
set -euo pipefail
cd "$(dirname "$0")"

version=${RTONE_VERSION:-1.0}
deb=rtone_linux_${version}.deb

command -v curl >/dev/null || { echo "curl is missing: apt install curl" >&2; exit 1; }
curl -fSL --proto '=https' -o "$deb.part" "https://www.radiotools.be/rtone/down/$deb"
if [ -n "${RTONE_SHA256:-}" ]; then
  echo "$RTONE_SHA256  $deb.part" | sha256sum -c -
fi
mv "$deb.part" "$deb"

sha256sum "$deb"
dpkg-deb -I "$deb"
dpkg-deb -c "$deb"
