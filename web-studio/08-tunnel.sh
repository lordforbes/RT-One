#!/bin/bash
# Phase 8 (optional): reach the web studio from anywhere, through a Cloudflare Tunnel.
#   ./08-tunnel.sh radio.example.com
# No port is opened. It only goes live when Cloudflare Access asks visitors to sign in first, so make
# the Access application for this address before you run this (see README.md). Safe to run again.
set -euo pipefail
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
host=${1:-}
[[ $host =~ ^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.){2,}[a-z]{2,}$ ]] || { echo "Usage: $0 radio.example.com" >&2; exit 1; }
name="rtone-studio-$(hostname -s)"
etc=/etc/rtone
port=8443
if [ -f $etc/studio.env ]; then port=$(sed -n 's/^STUDIO_PORT=//p' $etc/studio.env); port=${port:-8443}; fi
curl -ksf -m 5 -o /dev/null "https://localhost:$port/" || { echo "The web studio isn't running. Run 04-web-studio.sh first." >&2; exit 1; }

if ! command -v cloudflared >/dev/null; then
  install -d -m 755 /usr/share/keyrings
  curl -fsSL https://pkg.cloudflare.com/cloudflare-main.gpg -o /usr/share/keyrings/cloudflare-main.gpg
  echo "deb [signed-by=/usr/share/keyrings/cloudflare-main.gpg] https://pkg.cloudflare.com/cloudflared any main" > /etc/apt/sources.list.d/cloudflared.list
  apt-get update -qq
  apt-get install -y -qq cloudflared
fi
if [ "${PREPARE:-}" = 1 ]; then cloudflared --version; exit 0; fi

# Creating the tunnel needs permission from your Cloudflare account. It is thrown away afterwards.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [ ! -s $etc/tunnel.json ] || [ "$(cat $etc/tunnel.host 2>/dev/null)" != "$host" ]; then
  zone=${host#*.}
  echo
  echo "Open the link below, sign in to Cloudflare and choose the domain $zone."
  echo
  HOME=$work cloudflared tunnel login
  cert=$work/.cloudflared/cert.pem
  if [ ! -s $etc/tunnel.json ]; then
    cloudflared --origincert "$cert" tunnel create --credentials-file "$work/tunnel.json" "$name"
    install -m 600 "$work/tunnel.json" $etc/tunnel.json
  fi
  id=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["TunnelID"])' $etc/tunnel.json)
  # An existing DNS record is never replaced: cloudflared stops with an error instead.
  cloudflared --origincert "$cert" tunnel route dns "$id" "$host" 2>&1 | tee "$work/dns"
  if grep -qF "$host." "$work/dns"; then
    echo "You chose another domain in Cloudflare, so the wrong DNS record was made (see above). Delete it there, then run this again." >&2
    exit 1
  fi
  echo "$host" > $etc/tunnel.host
fi
id=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["TunnelID"])' $etc/tunnel.json)

# Is a sign-in asked for? Cloudflare's own answer also names the team and the application.
front() {
  local ip
  ip=$(curl -s -m 8 -H 'accept: application/dns-json' "https://cloudflare-dns.com/dns-query?name=$host&type=A" |
    python3 -c 'import json,sys; print(next((a["data"] for a in json.load(sys.stdin).get("Answer",[]) if a["type"]==1),""))' 2>/dev/null) || true
  [ -n "$ip" ] || return 0
  curl -s -m 10 -o /dev/null -w '%{redirect_url}' --resolve "$host:443:$ip" "https://$host/" || true
}
echo "Checking that Cloudflare Access protects $host"
team='' aud=''
for _ in $(seq "${TRIES:-18}"); do
  to=$(front)
  if [[ $to =~ ^https://([a-z0-9-]+)\.cloudflareaccess\.com/ ]]; then
    team=${BASH_REMATCH[1]}
    if [[ $to =~ [?\&]kid=([0-9a-f]{64})(\&|$) ]]; then aud=${BASH_REMATCH[1]}; fi
    break
  fi
  sleep 5
done
if [ -z "$team" ] || [ -z "$aud" ]; then
  systemctl disable --now rtone-tunnel 2>/dev/null || true
  echo "Not switched on: $host doesn't ask visitors to sign in yet." >&2
  echo "In Cloudflare, add an Access application for $host, then run this again." >&2
  exit 1
fi

# cloudflared checks every visitor's pass as well, so the studio stays closed if Access is ever removed.
cat > "$work/tunnel.yml" <<Y
tunnel: $id
credentials-file: /run/credentials/rtone-tunnel.service/tunnel.json
ingress:
  - hostname: $host
    service: https://127.0.0.1:$port
    originRequest:
      originServerName: $(hostname -s)
      caPool: /run/credentials/rtone-tunnel.service/studio.crt
      access:
        required: true
        teamName: $team
        audTag:
          - $aud
  - service: http_status:404
Y
cloudflared --config "$work/tunnel.yml" tunnel ingress validate
install -m 600 "$work/tunnel.yml" $etc/tunnel.yml
install -m 644 rtone-tunnel.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable rtone-tunnel
systemctl restart rtone-tunnel

for _ in $(seq 20); do curl -sf -m 3 -o /dev/null http://127.0.0.1:20241/ready && break; sleep 1; done
curl -sf -m 3 -o /dev/null http://127.0.0.1:20241/ready || { echo "The tunnel did not connect: journalctl -u rtone-tunnel -n 50" >&2; exit 1; }
if [[ $(front) != "https://$team.cloudflareaccess.com/"* ]]; then
  systemctl disable --now rtone-tunnel
  echo "Switched off again: $host no longer asks for a sign-in." >&2
  exit 1
fi
echo "ok    tunnel connected, sign-in required (team $team)"
echo "Open  https://$host"
