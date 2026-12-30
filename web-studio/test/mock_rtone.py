#!/usr/bin/env python3
"""A stand-in for RT One's remote control server, for testing the web studio without a station.

Follows the calls and frames used by RT One's own web/app.js and web/live-worker.js.
Usage: mock_rtone.py CERT KEY [PORT]     Account: test / test
"""
import asyncio, base64, hashlib, io, json, math, ssl, struct, sys, time, wave
from urllib.parse import unquote

SONGS = [dict(id=i, title=t, artist=a, album="", genre=g, style="", genre3="", year=y, duration=d, enabled=i != 4)
         for i, (t, a, g, y, d) in enumerate([("Harbour Lights", "The Quays", "Pop", 2019, 201), ("Été sans fin", "Nora Vale", "Pop", 2021, 187),
                                              ("Signal Lost", "Relay", "Rock", 1998, 244), ("Old Reel", "Tape Club", "Funk", 1979, 312)], 1)]
JINGLES = [dict(id=1, title="Top of hour", family="ID", group="Station", duration=8, enabled=True, path="/x.wav", marks={}, fade_out=0, volume=1, lufs=0, peak=0)]
S = dict(uid=100, queue=[], history=[], chat=[dict(id=1, **{"from": "Studio", "time": "09:00", "text": "Morning <b>all</b>"})], log=[],
         flags=dict(paused=False, automatic=True, block=False, skip_intro=False, loop_intro=False, ignore_mix_end=False, refrain=False, repeat=False),
         start=time.time(), current=None, talk=False, voice=0, note="", note_no=0, live=True)
STEPS = [7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767]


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
            now = (len(S["queue"]), S["note_no"])
            if now != seen:
                send(b"\x0e" + json.dumps(dict(note=S["note"], note_no=S["note_no"])).encode()); seen = now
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
            elif d[0] == 8:
                c = json.loads(d[1:]); S["log"].append(f"{c['what']} {c['on']}")
                key = {"pause": "paused", "auto": "automatic"}.get(c["what"], c["what"])
                if key in S["flags"]: S["flags"][key] = c["on"]
                elif key == "stop": S["current"] = None; S["flags"]["automatic"] = False
                elif S["flags"]["block"]: say("La playlist est verrouillée (« Bloc ») : rien n'a été changé")
                elif key == "clear": S["queue"].clear()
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
        body = json.loads(await reader.readexactly(int(h["content-length"]))) if h.get("content-length") else {}
        code, kind, out = 200, "application/json", {}
        if path == "/test/state": out = {k: S[k] for k in ("log", "voice", "flags")} | dict(queue=[q["title"] for q in S["queue"]])
        elif path == "/test/live": S["live"] = body["on"]
        elif path == "/api/ping": out = dict(app="RT One")
        elif unquote(h.get("authorization", "")) not in ("Session ok", "User test:test"): code, out = 401, dict(error="Accès refusé")
        elif path == "/api/me": out = dict(username="test", live=S["live"])
        elif path == "/api/session": out = dict(session="Session ok")
        elif path == "/api/air": out = air()
        elif path == "/api/catalog": out = dict(songs=SONGS, jingles=JINGLES)
        elif path.startswith("/api/audio/"): kind, out = "audio/wav", beep()
        elif path.startswith("/api/chat") and method == "POST": S["chat"].append(dict(id=len(S["chat"]) + 1, **{"from": "test", "time": "09:01", "text": body["text"]}))
        elif path.startswith("/api/chat"): out = dict(last_id=len(S["chat"]), messages=[m for m in S["chat"] if m["id"] > int(path.split("=")[1])])
        elif path == "/api/queue/action":
            q = S["queue"]
            i = next((i for i, x in enumerate(q) if x["uid"] == body.get("uid")), None)
            if S["flags"]["block"]: code, out = 409, dict(error="La playlist est verrouillée (« Bloc ») : rien n'a été changé")
            elif body["action"] == "insert":
                at = min(int(body["at"]), len(q)); q[at:at] = [item(x["title"].split(" - ")[-1], x["title"].split(" - ")[0], 200, x["kind"]) for x in body["items"]]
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
