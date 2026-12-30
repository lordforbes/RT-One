#!/bin/bash
# Phase 5: stream RT One to one or more Icecast servers.
#
#   ./05-encoders.sh HOST:PORT/MOUNT [HOST:PORT/MOUNT ...]
#
# Asks for the source password (it is not shown), checks it with each server, replaces the
# encoder list in RT One, restarts it and waits until each stream carries sound.
# Optional: BITRATE=192  CODEC=Mp3 (Mp3, Aac, Opus, OggVorbis)
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
[ $# -gt 0 ] || { sed -n '4,8p' "$0" | cut -c3- >&2; exit 1; }
export RTONE_DATA=${RTONE_DATA:-/home/rtone/.local/share/rt-one} RTONE_SERVICE=${RTONE_SERVICE:-rtone}
export BITRATE=${BITRATE:-192} CODEC=${CODEC:-Mp3}
exec python3 -I - "$@" <<'PY'
import base64, getpass, json, os, re, shutil, socket, subprocess, sys, time, urllib.request

DATA, SERVICE = os.environ["RTONE_DATA"], os.environ["RTONE_SERVICE"]
TYPES = {"Mp3": "audio/mpeg", "Aac": "audio/aac", "Opus": "application/ogg", "OggVorbis": "application/ogg"}
CODEC, BITRATE = os.environ["CODEC"], int(os.environ["BITRATE"])
if CODEC not in TYPES:
    sys.exit(f"CODEC must be one of: {', '.join(TYPES)}")

servers = []
for a in sys.argv[1:]:
    m = re.fullmatch(r"(?:http://)?([A-Za-z0-9.-]+):(\d+)(/[\w./-]+)", a)
    if not m:
        sys.exit(f"{a}: expected HOST:PORT/MOUNT, for example 192.168.1.10:8000/live")
    servers.append((m[1], int(m[2]), m[3]))


def try_password(host, port, mount, password):
    """Opens the mount for an instant, as an encoder does. Returns '' when accepted."""
    auth = base64.b64encode(f"source:{password}".encode()).decode()
    try:
        with socket.create_connection((host, port), 5) as s:
            s.settimeout(8)
            s.sendall(f"PUT {mount} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: Basic {auth}\r\nContent-Type: {TYPES[CODEC]}\r\nIce-Public: 0\r\nExpect: 100-continue\r\n\r\n".encode())
            code = s.recv(200).split(b" ")[1:2]
    except OSError as e:
        return f"not reachable ({e.strerror or e})"
    code = code[0].decode() if code else "nothing"
    return {"100": "", "200": "", "401": "password refused", "403": "refused: the mount is in use, or the server is full"}.get(code, f"answered {code}")


# The script itself comes in on stdin, so the password is read from the terminal.
password = getpass.getpass("Icecast source password (not shown): ")
if not password:
    sys.exit("No password given. Nothing was changed.")
good = []
for host, port, mount in servers:
    # A running encoder already holds its own mount.
    bad = try_password(host, port, mount, password)
    print(f"{'FAIL ' if bad else 'ok   '} {host}:{port}{mount} {bad or 'password accepted'}")
    if not bad:
        good.append((host, port, mount))
if len(good) < len(servers):
    sys.exit("\nNothing was changed. Fix the failures, or run it again without those servers.\n"
             f"If RT One is already streaming there, stop it first: systemctl stop {SERVICE}")

files = [f for f in (f"{DATA}/station.json", f"{DATA}/data/webcast.json") if os.path.exists(f)]
if not files:
    sys.exit("RT One hasn't saved its settings yet. Change and save any setting in its window, then run this again.")
subprocess.run(["systemctl", "stop", SERVICE], check=True)
try:
    for f in files:
        st = os.stat(f)
        with open(f, encoding="utf-8") as fh:
            whole = json.load(fh)
        cast = whole["webcast"] if f.endswith("station.json") else whole
        base = dict(kind="Icecast", stream_id=1, https=False, trusted="", level=100, apply_dsp=True, stats_url="", admin_user="", admin_password="")
        cast["encoders"] = [dict(base, enabled=True, codec=CODEC, bitrate=BITRATE, mono=False, host=h, port=p, mount=m, username="source", password=password) for h, p, m in good]
        shutil.copy2(f, f + ".before-encoders")
        tmp = f + ".new"
        with os.fdopen(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w", encoding="utf-8") as fh:
            json.dump(whole, fh, ensure_ascii=False)
        os.chown(tmp, st.st_uid, st.st_gid)
        os.replace(tmp, f)
    # RT One keeps this password as plain text when there is no system keyring.
    os.chmod(DATA, 0o700)
finally:
    subprocess.run(["systemctl", "start", SERVICE], check=True)

print("\nRT One restarted. Waiting for the streams.")
waiting, end = list(good), time.time() + 60
while waiting and time.time() < end:
    time.sleep(2)
    for s in list(waiting):
        host, port, mount = s
        try:
            with urllib.request.urlopen(f"http://{host}:{port}{mount}", timeout=8) as r:
                got = len(r.read(20000))
        except OSError:
            continue
        if got:
            print(f"ok    {host}:{port}{mount} is streaming")
            waiting.remove(s)
for host, port, mount in waiting:
    print(f"FAIL  {host}:{port}{mount} did not start. In RT One, see Configuration > Encoders.")
sys.exit(1 if waiting else 0)
PY
