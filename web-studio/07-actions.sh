#!/bin/bash
# Phase 7 (optional): adds ready-made switches to RT One, shown under Station in the web studio:
# encoders, commercials, scheduled playlists and events, each on and off.
# RT One restarts, so what is on air stops for a few seconds. Safe to run again.
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "Run this as root (sudo)." >&2; exit 1; }
export RTONE_DATA=${RTONE_DATA:-/home/rtone/.local/share/rt-one} RTONE_SERVICE=${RTONE_SERVICE:-rtone}
exec python3 -I - <<'PY'
import json, os, shutil, subprocess, sys

DATA, SERVICE = os.environ["RTONE_DATA"], os.environ["RTONE_SERVICE"]
everything = lambda on: {"Encoder": {"index": None, "name": "", "on": on}}
SETS = [("Encoders on", everything(True)), ("Encoders off", everything(False)), ("Commercials on", "EnableSequences"), ("Commercials off", "DisableSequences"),
        ("Scheduled playlists on", {"Playlists": True}), ("Scheduled playlists off", {"Playlists": False}), ("Events on", {"Events": True}), ("Events off", {"Events": False})]
FIRST = 900_000_001  # far from the numbers RT One gives out itself

files = [f for f in (f"{DATA}/station.json", f"{DATA}/data/settings.json") if os.path.exists(f)]
if not files:
    sys.exit("RT One hasn't saved its settings yet. Change and save any setting in its window, then run this again.")
subprocess.run(["systemctl", "stop", SERVICE], check=True)
try:
    for f in files:
        st = os.stat(f)
        with open(f, encoding="utf-8") as fh:
            whole = json.load(fh)
        settings = whole["settings"] if f.endswith("station.json") else whole
        own = [s for s in settings.get("action_sets", []) if not s["name"].startswith("Studio: ")]
        settings["action_sets"] = own + [{"id": FIRST + i, "name": f"Studio: {name}", "list": [command]} for i, (name, command) in enumerate(SETS)]
        shutil.copy2(f, f + ".before-actions")
        os.chmod(f + ".before-actions", 0o600)
        tmp = f + ".new"
        with os.fdopen(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, st.st_mode & 0o777), "w", encoding="utf-8") as fh:
            json.dump(whole, fh, ensure_ascii=False)
        os.chown(tmp, st.st_uid, st.st_gid)
        os.replace(tmp, f)
finally:
    subprocess.run(["systemctl", "start", SERVICE], check=True)
print("ok    switches added. They appear under Station in the web studio.")
PY
