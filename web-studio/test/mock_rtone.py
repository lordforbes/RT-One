#!/usr/bin/env python3
"""A stand-in for RT One's remote control server, for testing the web studio without a station.

Formats were recorded from RT One 1.0.
Follows the calls and frames used by RT One's own web/app.js and web/live-worker.js.
Usage: mock_rtone.py CERT KEY [PORT]     Account: test / test
"""
import asyncio, base64, hashlib, io, json, math, ssl, struct, sys, time, wave
from urllib.parse import unquote

SONGS = [dict(id=i, title=t, artist=a, album="", genre=g, style="", genre3="", year=y, duration=d, enabled=i != 4)
         for i, (t, a, g, y, d) in enumerate([("Harbour Lights", "The Quays", "Pop", 2019, 201), ("Été sans fin", "Nora Vale", "Pop", 2021, 187),
                                              ("Signal Lost", "Relay", "Rock", 1998, 244), ("Old Reel", "Tape Club", "Funk", 1979, 312)], 1)]
JINGLES = [dict(id=1, title="Top of hour", family="ID", group="Station", duration=8, enabled=True, path="/x.wav", marks=dict(start=0, end=8), fade_out=0, volume=1, lufs=0, peak=0)]
S = dict(uid=100, queue=[], history=[], chat=[dict(id=1, **{"from": "Studio", "time": "09:00", "text": "Morning <b>all</b>"})], log=[],
         flags=dict(paused=False, automatic=True, block=False, skip_intro=False, loop_intro=False, ignore_mix_end=False, refrain=False, repeat=False),
         start=time.time(), current=None, talk=False, voice=0, note="", note_no=0, live=True)
STEPS = [7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767]


DAYS = [True] * 7
MARKS = dict(start=0.0, intro=12.0, refrain_in=0.0, refrain_out=0.0, outro=0.0, end=0.0, fade_in=0.0)
SHEETS = {x["id"]: dict(x, category="Gold", language="English", rating=5, weight=5, bpm=0.0, path=f"D:\\Music\\{x['title']}.mp3", marks=dict(MARKS, end=x["duration"]), fade_out=0.0, liner="",
                        hours=[True] * 24, days=list(DAYS), months=[True] * 12, active_from="", expiration="", plays=0, last_play=0, added=0, comment="", hitlist=False, enabled=x["enabled"], points="Unknown") for x in SONGS}
LISTS, LOCKS, RUNS, VOICE = {}, {}, [], {}
SEQS = [dict(id=50 + h, title="BREAK", comment="", content=[], days=DAYS, duration=116.0, enabled=True, start_date="", end_date="", forced=False, spots=3, time=h * 3600) for h in (9, 21)]
EVENTS = [dict(id=70, name="Flash", action="Play the file flash.mp3", mode="Play immediately", comment="", date_from="", date_to="", days=DAYS, enabled=True, hourly=False, time=28800),
          dict(id=71, name="Jingle hour", action="Play a file", mode="Wait", comment="", date_from="", date_to="", days=[True] * 5 + [False] * 2, enabled=True, hourly=True, time=36000)]
BASE = dict(no=1000)


def full(it):
    it = dict(dict(uid=0, kind="Song", title="", path="", song_id=None, marks=dict(MARKS), rule=None, sequence_id=None, template_id=None, drawn=False), **it)
    if it["song_id"] in SHEETS:
        x = SHEETS[it["song_id"]]
        it.update(path=x["path"], title=f"{x['title']}.mp3 - {x['artist']} - {x['title']}", marks=x["marks"])
    return it


def playlist(p):
    flags = dict.fromkeys(("nonstop", "stop_current", "no_cut", "append_previous", "shuffle", "cancel_if_missing", "hide_title", "ignore_distance"), False)
    p = dict(dict(id=0, title="New List", comment="", kind="Scheduled", start_minute=0, start_second=0, start_date="", end_date="", scheduled=True, days=list(DAYS), items=[], template_items=[], rev=0, **flags), **p)
    return dict(p, items=[full(i) for i in p["items"]])


def keep(p):
    p = playlist(p)
    p["id"] = p["id"] or 1000 + len(LISTS)
    p["rev"] += 1
    LISTS[p["id"]] = json.loads(json.dumps(p))
    for i in LISTS[p["id"]]["items"]:
        if not i["uid"]:
            S["uid"] += 1; i["uid"] = S["uid"]
    BASE["no"] += 1
    return p


keep(dict(title="Breakfast", start_minute=360, items=[dict(song_id=1), dict(song_id=2), dict(song_id=3)]))
keep(dict(title="Hour clock", kind="Template", items=[dict(kind="Comment", title="Top")]))


def catalog():
    size = lambda p: sum(i["marks"]["end"] - i["marks"]["start"] for i in p["items"])
    return dict(songs=[dict(x) for x in SHEETS.values()], jingles=JINGLES, sequences=SEQS, events=EVENTS, ext_streams=[], categories=["Hits", "Gold"], genres=["Pop", "Rock", "Funk"], languages=["English", "French"],
                act=dict(encoders=[], sets=[[5, "Start the news stream"], [901, "Studio: Encoders on"], [902, "Studio: Encoders off"]]),
                playlists=[dict(id=p["id"], title=p["title"], kind=p["kind"].lower(), days=p["days"], start_minute=p["start_minute"], start_second=p["start_second"], start_date=p["start_date"], end_date=p["end_date"],
                                item_count=len(p["items"]), duration=size(p), rev=p["rev"], locked_by=LOCKS.get(p["id"]), nonstop=False, updated_at="") for p in LISTS.values()])


def lists(method, path, body):
    """The /api/playlists calls."""
    if path == "/api/playlists/generate":
        for i in body["items"]:
            if i.get("rule") is not None and i.get("kind", "Song") == "Song" and not i.get("song_id"):
                fit = [x for x in SHEETS.values() if not i["rule"].get("styles") or x["genre"] in i["rule"]["styles"]]
                if fit: i["song_id"] = fit[0]["id"]
        return 200, playlist(body)
    if path in ("/api/playlists/lock", "/api/playlists/unlock", "/api/playlists/delete"):
        i = body.get("id")
        if not body.get("user") or i not in LISTS: return 400, dict(error="Demande invalide")
        if LOCKS.get(i, "test") != "test": return 409, dict(error="Déjà ouverte", locked_by=LOCKS[i])
        LOCKS.pop(i, None)
        if path.endswith("/lock"): LOCKS[i] = "test"
        if path.endswith("delete"): LISTS.pop(i); BASE["no"] += 1
        return 200, dict(ok=True, id=i, locked_by=LOCKS.get(i))
    if method == "POST":
        old = LISTS.get(body["id"])
        if old and old["rev"] != body["rev"]: return 409, dict(current_rev=old["rev"], error="Cette playlist a été modifiée dans RT One entre-temps")
        return 200, keep(body)
    p = LISTS.get(int(path.split("/")[-1]))
    return (200, p) if p else (404, dict(error="Playlist introuvable"))


def songs(method, path, body, raw):
    if path.startswith("/api/library/add"):
        name = unquote(path.split("name=")[1])
        if not name.endswith((".wav", ".mp3")): return 400, dict(error="Format non accepté : envoyez un fichier wav, mp3")
        i = max(SHEETS) + 1
        SHEETS[i] = dict(SHEETS[1], id=i, title=name.rsplit(".", 1)[0], artist="", album="", genre="Pop", category="Hits", path=f"/music/{name}", size=len(raw)); BASE["no"] += 1
        return 200, SHEETS[i]
    if path == "/api/library/csv": return 200, dict(count=len(SHEETS), text="\ufeffArtist;Title\r\n")
    if path == "/api/library/delete":
        for i in body["ids"]: SHEETS.pop(i, None)
        BASE["no"] += 1
        return 200, []
    i = int(path.split("/")[-1])
    if method == "POST": SHEETS[i] = body["sheet"]; BASE["no"] += 1
    return 200, SHEETS[i]


def item(title, artist, dur, kind="Song", intro=12):
    S["uid"] += 1
    return dict(uid=S["uid"], kind=kind, title=title, artist=artist, intro=intro, outro=5, duration=dur, song_id=None, time_label="10:15:00")


def advance():
    if S["current"]:
        S["history"].insert(0, S["current"])
    S["current"] = S["queue"].pop(0) if S["queue"] else None
    S["start"] = time.time()


for s in SONGS[:3]:
    S["queue"].append(item(s["title"], s["artist"], s["duration"]))
advance()


def status():
    c = S["current"]
    pos = time.time() - S["start"] if c else 0
    return dict(S["flags"], current=c, current_pos=pos, current_len=c["duration"] if c else 0, current_intro_left=max(0, 12 - pos) if c else 0,
                current_outro_left=c["duration"] - 5 - pos if c else 0, live_talk=S["talk"], level=.5)


def air():
    return dict(status(), station="Test FM", queue=S["queue"][:40], queue_len=len(S["queue"]), history=S["history"][:15], live_user=None,
                current_playlist="Morning", next_playlist="11:00  Midday", next_ad="10:30:00  Break", next_event="12:00:00  News")


def say(note=""):
    S["note"] = note
    S["note_no"] += bool(note)


def beep():
    f = io.BytesIO()
    with wave.open(f, "wb") as w:
        w.setparams((1, 2, 8000, 0, "NONE", ""))
        w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(i / 3))) for i in range(16000)))
    return f.getvalue()


def adpcm(pcm, st):
    out = bytearray(struct.pack("<IHhBx", 48000, len(pcm), st[0], st[1])) + bytearray((len(pcm) + 1) // 2)
    for i, x in enumerate(pcm):
        step, left, code = STEPS[st[1]], abs(x - st[0]), 8 if x < st[0] else 0
        by = step >> 3
        for bit, part in ((4, step), (2, step >> 1), (1, step >> 2)):
            if left >= part:
                code |= bit; left -= part; by += part
        st[0] = max(-32768, min(32767, st[0] - by if code & 8 else st[0] + by))
        st[1] = max(0, min(88, st[1] + [-1, -1, -1, -1, 2, 4, 6, 8][code & 7]))
        out[10 + (i >> 1)] |= code << 4 if i & 1 else code
    return bytes(out)


async def ws(headers, reader, writer):
    accept = base64.b64encode(hashlib.sha1((headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
    writer.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n".encode())

    def send(data, op=2):
        n = len(data)
        writer.write(bytes([0x80 | op]) + (bytes([n]) if n < 126 else b"\x7e" + struct.pack(">H", n) if n < 65536 else b"\x7f" + struct.pack(">Q", n)) + data)

    async def recv():
        a, b = await reader.readexactly(2)
        n = b & 127
        if n == 126: n = struct.unpack(">H", await reader.readexactly(2))[0]
        elif n == 127: n = struct.unpack(">Q", await reader.readexactly(8))[0]
        mask = await reader.readexactly(4)
        data = await reader.readexactly(n)
        return a & 15, bytes(x ^ mask[i & 3] for i, x in enumerate(data))

    _, auth = await recv()
    if not auth.decode().startswith(("Session ok", "User test:test")):
        return send(json.dumps(dict(code=401, error="refused")).encode(), 1)
    send(json.dumps(dict(code=101)).encode(), 1)

    async def feed():
        st, n, seen = [0, 0], 0, None
        while True:
            send(b"\x12" + adpcm([int(6000 * math.sin((n + i) * 2 * math.pi * 440 / 48000)) for i in range(960)], st))
            n += 960
            if n % 9600 == 0: send(b"\x0c" + json.dumps(status()).encode())
            now = ([q["uid"] for q in S["queue"]], S["note_no"])
            if now != seen:
                send(b"\x0e" + json.dumps(dict(note=S["note"], note_no=S["note_no"], ack=S.get("ack", 0), ids=[], items=S["queue"][:20])).encode()); seen = now
            await writer.drain()
            await asyncio.sleep(.02)
    task = asyncio.create_task(feed())
    try:
        while True:
            op, d = await recv()
            if op == 8: break
            if not d: continue
            if d[0] == 1 and S["talk"]: S["voice"] += len(d)
            elif d[0] == 2: S["talk"] = d[1] == 1; S["log"].append(f"talk {d[1]}")
            elif d[0] in (3, 6): advance(); S["log"].append(f"next {d[0]}")
            elif d[0] == 4: send(b"\x0b" + d[1:9] + struct.pack("<I", 20))
            elif d[0] == 7:
                e = json.loads(d[1:]); S["ack"] = e["seq"]
                if S["flags"]["block"]: say("La playlist est verrouillée (« Bloc ») : rien n'a été changé"); continue
                by = {q["uid"]: q for q in S["queue"]}; moved = [by[r["uid"]] for r in e["rows"] if r["uid"] in by]
                S["queue"] = moved + [q for q in S["queue"] if q["uid"] not in e["base"]]
            elif d[0] == 8:
                c = json.loads(d[1:]); S["log"].append(f"{c['what']} {c['on']}")
                key = {"pause": "paused", "auto": "automatic"}.get(c["what"], c["what"])
                if key in S["flags"]: S["flags"][key] = c["on"]
                elif key == "stop": S["current"] = None; S["flags"]["automatic"] = False
                elif S["flags"]["block"]: say("La playlist est verrouillée (« Bloc ») : rien n'a été changé")
                elif key == "clear": S["queue"].clear()
                elif key in ("load", "load_top", "replace"):
                    if c["id"] not in LISTS: say("Cette playlist n'existe plus dans RT One"); continue
                    new = [item(i["title"], "", 60, i["kind"]) for i in LISTS[c["id"]]["items"]]
                    S["queue"] = new if key == "replace" else new + S["queue"] if key == "load_top" else S["queue"] + new
                elif key == "append": S["queue"] += [item(i["title"], "", 0, i["kind"]) for i in c["items"]]
    except (asyncio.IncompleteReadError, OSError):
        pass
    finally:
        S["talk"] = False
        task.cancel()


async def handle(reader, writer):
    try:
        head = (await reader.readuntil(b"\r\n\r\n")).decode().split("\r\n")
        method, path, _ = head[0].split(" ")
        h = {k.lower(): v.strip() for k, v in (x.split(":", 1) for x in head[1:] if x)}
        if path == "/api/live/web":
            return await ws(h, reader, writer)
        raw = await reader.readexactly(int(h.get("content-length") or 0))
        body = json.loads(raw) if raw and "library/add" not in path and "voicetracks" not in path else {}
        code, kind, out = 200, "application/json", {}
        if path == "/test/state": out = {k: S[k] for k in ("log", "voice", "flags")} | dict(queue=[q["title"] for q in S["queue"]], paths=[q.get("path") for q in S["queue"]], files=VOICE, lists=list(LISTS.values()), songs=list(SHEETS.values()), locks=list(LOCKS), runs=RUNS)
        elif path == "/test/lock": LOCKS[body["id"]] = "Anna"
        elif path == "/test/next": advance()
        elif path == "/test/touch": keep(LISTS[body["id"]])
        elif path == "/test/live": S["live"] = body["on"]
        elif path == "/api/ping": out = dict(app="RT One")
        elif unquote(h.get("authorization", "")) not in ("Session ok", "User test:test"): code, out = 401, dict(error="Accès refusé")
        elif path == "/api/me":
            may = dict.fromkeys(("add", "edit", "delete"), S["live"])
            out = dict(username="test", live=S["live"], is_admin=False, playlists=may, songs=may, ads=may, news=may, only=[], reads=dict(playlists=True, songs=True, ads=True, news=True))
        elif path == "/api/status": out = dict(base_no=BASE["no"], encoders_active=1, encoders_total=2, encoders_bad=False, logger_active=True, alerts=[], locked=[])
        elif path.startswith("/api/playlists"): code, out = lists(method, path, body)
        elif path.startswith(("/api/songs/", "/api/library/")): code, out = songs(method, path, body, raw)
        elif path.startswith("/api/voicetracks?name="):
            VOICE[f"/voice/{path.split('=')[1]}"] = len(raw)
            out = dict(ok=True, item=dict(uid=0, kind="VoiceTrack", title="x.wav", path=f"/voice/{path.split('=')[1]}", marks=dict(MARKS, end=2.4)))
        elif path == "/api/actions/run": RUNS.append(body["id"])
        elif path == "/api/session": out = dict(session="Session ok")
        elif path == "/api/air": out = air()
        elif path == "/api/catalog": out = catalog()
        elif path == "/api/audio/4": code, out = 404, dict(error="Old Reel.mp3 : il est introuvable sur le PC de RT One")
        elif path.startswith("/api/audio/"): kind, out = "audio/wav", beep()
        elif path.startswith("/api/chat") and method == "POST": S["chat"].append(dict(id=len(S["chat"]) + 1, **{"from": "test", "time": "09:01", "text": body["text"]}))
        elif path.startswith("/api/chat"): out = dict(last_id=len(S["chat"]), messages=[m for m in S["chat"] if m["id"] > int(path.split("=")[1])])
        elif path == "/api/queue/action":
            q = S["queue"]
            i = next((i for i, x in enumerate(q) if x["uid"] == body.get("uid")), None)
            if any(x["kind"] in ("File", "VoiceTrack") and x["path"] not in VOICE for x in body.get("items", [])): code, out = 403, dict(error="Ce fichier n'est pas connu de RT One")
            elif S["flags"]["block"]: code, out = 409, dict(error="La playlist est verrouillée (« Bloc ») : rien n'a été changé")
            elif body["action"] == "insert":
                at = min(int(body["at"]), len(q)); q[at:at] = [item(x["title"], "", x["marks"]["end"], x["kind"]) | dict(path=x["path"]) if x["kind"] == "VoiceTrack" else item(x["title"].split(" - ")[-1], x["title"].split(" - ")[0], 200, x["kind"]) for x in body["items"]]
            elif i is None: code, out = 409, dict(error="Cette ligne n'est plus dans la file")
            elif body["action"] == "move_top": q.insert(0, q.pop(i))
            elif body["action"] == "remove": q.pop(i)
        else: code, out = 404, dict(error="?")
        data = out if isinstance(out, bytes) else json.dumps(out).encode()
        writer.write(f"HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nContent-Length: {len(data)}\r\n\r\n".encode() + data)
        await writer.drain()
    except (asyncio.IncompleteReadError, OSError):
        pass
    finally:
        writer.close()


async def main():
    tls = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
    tls.load_cert_chain(sys.argv[1], sys.argv[2])
    port = int(sys.argv[3]) if len(sys.argv) > 3 else 9420
    async with await asyncio.start_server(handle, "127.0.0.1", port, ssl=tls) as s:
        await s.serve_forever()

asyncio.run(main())
