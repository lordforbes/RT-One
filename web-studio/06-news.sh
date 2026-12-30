#!/bin/bash
# Phase 6 (optional): the news assistant. Run after 04-web-studio.sh. Safe to run again.
# Installs Piper, an AI voice that runs on this machine, with British voices.
# Optional: OLLAMA=http://HOST:11434 MODEL=name, used only the first time.
set -euo pipefail
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
[ -d /opt/rtone-studio ] || { echo "Run ./04-web-studio.sh first." >&2; exit 1; }

command -v ffmpeg >/dev/null || apt-get install -y --no-install-recommends ffmpeg
python3 -c 'import ensurepip' 2>/dev/null || { apt-get update; apt-get install -y --no-install-recommends python3-venv; }
install -d -m 755 /opt/rtone-news /opt/rtone-news/voices
[ -x /opt/rtone-news/venv/bin/python ] || python3 -m venv /opt/rtone-news/venv
/opt/rtone-news/venv/bin/pip install -q --disable-pip-version-check 'piper-tts>=1.5,<2'

# Both are CC BY 4.0, which allows broadcasting with credit: see README.md.
base=https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB
for voice in cori alba; do
  for ext in onnx.json onnx; do
    f=en_GB-$voice-medium.$ext
    [ -s "/opt/rtone-news/voices/$f" ] && continue
    curl -fsSL --proto '=https' -o "/opt/rtone-news/voices/$f.part" "$base/$voice/medium/$f"
    mv "/opt/rtone-news/voices/$f.part" "/opt/rtone-news/voices/$f"
  done
done

install -m 644 news/news.py /opt/rtone-news/news.py
install -m 644 rtone-news.service /etc/systemd/system/
install -d -m 750 -o rtone -g rtone /var/lib/rtone-news
data=/home/rtone/.local/share/rt-one
if [ -d "$data" ] && [ ! -d "$data/VoiceTracks" ]; then install -d -o rtone -g rtone "$data/VoiceTracks"; fi
if [ ! -f /var/lib/rtone-news/settings.json ] && [ -n "${OLLAMA:-}" ]; then
  python3 -I -c 'import json, sys; json.dump({"ollama": sys.argv[1], "model": sys.argv[2]}, open("/var/lib/rtone-news/settings.json", "w"))' "$OLLAMA" "${MODEL:-}"
  chown rtone:rtone /var/lib/rtone-news/settings.json; chmod 600 /var/lib/rtone-news/settings.json
fi
systemctl daemon-reload
systemctl enable rtone-news
systemctl restart rtone-news
sleep 2
systemctl is-active -q rtone-news || { echo "It did not start: journalctl -u rtone-news -n 50" >&2; exit 1; }
echo "ok    the news assistant is running. Open News in the web studio to set it up."
