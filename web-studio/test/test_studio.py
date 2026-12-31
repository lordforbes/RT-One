#!/usr/bin/env python3
"""Runs the studio in a real browser against mock_rtone.py. Needs: pip install playwright, and Chrome."""
import re, json, os, socket, ssl, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

HERE = Path(__file__).resolve().parent
PORT, MOCK = 18443, 19420
SHOTS = os.environ.get("SHOTS")
tmp = tempfile.mkdtemp()
crt, key = f"{tmp}/c", f"{tmp}/k"
subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=localhost", "-keyout", key, "-out", crt], check=True, capture_output=True)
(novnc := Path(tmp) / "novnc" / "app").mkdir(parents=True); (novnc.parent / "vnc.html").write_text("<!doctype html><title>desk</title><script src='app/ui.js'></script><p>desk"); (novnc / "ui.js").write_text("document.title='desk up'"); (novnc / "secret.pl").write_text("x")
env = dict(os.environ, STUDIO_NOVNC=str(novnc.parent), STUDIO_PORT=str(PORT), STUDIO_BIND="127.0.0.1", STUDIO_CERT=crt, STUDIO_KEY=key, STUDIO_RTONE=f"127.0.0.1:{MOCK}")
studio = subprocess.Popen([sys.executable, HERE.parent / "server.py"], env=env)
mock = subprocess.Popen([sys.executable, HERE / "mock_rtone.py", crt, key, str(MOCK)])
loose = ssl._create_unverified_context()
URL = f"https://localhost:{PORT}"


def raw(data, tls=True):
    if b"Connection:" not in data: data = data.replace(b"\r\n\r\n", b"\r\nConnection: close\r\n\r\n", 1)
    s = socket.create_connection(("127.0.0.1", PORT), 5)
    if tls: s = loose.wrap_socket(s, server_hostname="localhost")
    s.sendall(data)
    out = b""
    while b := s.recv(65536): out += b
    return out.decode("latin-1")


def mocked(path="/test/state", body=None):
    r = urllib.request.Request(f"https://localhost:{MOCK}{path}", data=json.dumps(body).encode() if body else None)
    return json.load(urllib.request.urlopen(r, context=loose))


def until(what, test, secs=6):
    end = time.time() + secs
    while time.time() < end:
        if test(): return print("ok   ", what)
        time.sleep(.1)
    raise AssertionError(f"{what}: {mocked()}")


try:
    time.sleep(1.2)
    # The server on its own
    assert "301" in (r := raw(b"GET /x HTTP/1.1\r\nHost: radio:8443\r\n\r\n", tls=False)) and "Location: https://radio:8443/x\r\n" in r
    assert " 400 " in raw(b"GET / HTTP/1.1\r\nHost: a/b\r\n\r\n", tls=False)
    for bad in ("/../server.py", "/server.py", "/%2e%2e/server.py", "/test/state", "//etc/passwd", "/desk/../server.py", "/desk/app/secret.pl", "/desk/"):
        assert " 404 " in raw(f"GET {bad} HTTP/1.1\r\nHost: a\r\n\r\n".encode()), bad
    assert " 405 " in raw(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\n\r\n")
    assert " 401 " in raw(b"GET /api/me HTTP/1.1\r\nHost: a\r\n\r\n")
    assert " 400 " in raw(b"nonsense\r\n\r\n")
    r = raw(b"GET /desk/vnc.html?path=ws HTTP/1.1\r\nHost: a\r\n\r\n"); assert "frame-ancestors 'self'" in r and "<p>desk" in r; assert "frame-ancestors 'none'" in raw(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")
    # Several requests on one connection, each answered exactly
    k = ssl._create_unverified_context().wrap_socket(socket.create_connection(("127.0.0.1", PORT)), server_hostname="localhost"); f = k.makefile("rb")
    def one(req):
        k.sendall(req); head = b""
        while not head.endswith(b"\r\n\r\n"): head += f.readline() or (_ for _ in ()).throw(AssertionError("closed early"))
        n = next(int(x.split(b":")[1]) for x in head.split(b"\r\n") if x.lower().startswith(b"content-length")); return int(head.split()[1]), head, f.read(n)
    A = b"Host: a\r\nAuthorization: User test:test\r\n"
    for _ in range(3):
        assert one(b"GET /version HTTP/1.1\r\n" + A + b"\r\n")[0] == 200; c, h, b = one(b"GET /api/ping HTTP/1.1\r\n" + A + b"\r\n"); assert c == 200 and b"keep-alive" in h, (c, h)
        c, h, b = one(b"POST /api/playlists/lock HTTP/1.1\r\n" + A + b"Content-Type: application/json\r\nContent-Length: 47\r\n\r\n" + json.dumps(dict(user="test", id=0)).encode().ljust(47)); assert c == 400, (c, b)
        assert one(b"GET /nothing HTTP/1.1\r\n" + A + b"\r\n")[0] == 404
    k.close(); print("ok    connections are reused")
    # Through Cloudflare: no RT One window, and wrong passwords are stopped per visitor
    C = b"Host: a\r\nCf-Connecting-Ip: 203.0.113.9\r\nConnection: close\r\n"
    assert " 404 " in raw(b"GET /desk/vnc.html HTTP/1.1\r\n" + C + b"\r\n").split("\r\n")[0]; assert '"desk": false' in raw(b"GET /version HTTP/1.1\r\n" + C + b"\r\n")
    codes = [raw(b"GET /api/me HTTP/1.1\r\n" + C + b"Authorization: User x:y\r\n\r\n").split()[1] for _ in range(17)]; assert codes == ["401"] * 15 + ["429"] * 2, codes
    assert raw(b"GET /api/me HTTP/1.1\r\nHost: a\r\nConnection: close\r\nAuthorization: User test:test\r\n\r\n").split()[1] == "200"; print("ok    outside visitors: no RT One window, wrong passwords stopped")
    print("ok    server: redirect, unknown paths, methods, proxy")

    with sync_playwright() as p:
        b = p.chromium.launch(channel="chrome", args=["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required"])
        ctx = b.new_context(ignore_https_errors=True, viewport=dict(width=1440, height=900))
        page = ctx.new_page()
        faults = []
        page.on("pageerror", lambda e: faults.append(str(e)))
        page.on("console", lambda m: faults.append(m.text) if m.type == "error" and "401" not in m.text and "404" not in m.text and "409" not in m.text and "502" not in m.text else None)
        shot = lambda n: SHOTS and page.screenshot(path=f"{SHOTS}/{n}.png")
        button = lambda name, **k: page.get_by_role("button", name=name, **k)
        page.goto(URL)
        page.fill("#user", "test"); page.fill("#pass", "wrong"); page.click("#login-btn")
        expect(page.locator("#login-error")).to_contain_text("not accepted"); shot("login")
        page.fill("#pass", "test"); page.click("#login-btn")
        expect(page.locator("#now-title")).to_have_text("Harbour Lights")
        assert "test:test" not in page.evaluate("JSON.stringify(localStorage)")
        print("ok    sign in, no password kept")
        expect(page.locator("#library li")).to_have_count(4)
        page.get_by_role("button", name="Preview Old Reel").click(); expect(page.locator("#toast")).to_contain_text("The audio file is missing"); print("ok    RT One's French reply is shown in English")
        page.fill("#search", "ete vale"); expect(page.locator("#library li")).to_have_count(1)
        page.locator("#library").get_by_role("button", name="Add to end").click()
        until("add to end", lambda: mocked()["queue"] == ["Été sans fin", "Signal Lost", "Été sans fin"])
        page.fill("#search", ""); page.select_option("#kind", "jingles")
        page.locator("#library").get_by_role("button", name="Play next").click()
        until("jingle to play next", lambda: mocked()["queue"][0] == "Top of hour")
        page.select_option("#kind", "songs")
        row = page.locator("#queue li", has_text="Signal Lost")
        expect(row).to_be_visible(); row.get_by_role("button", name="Play next").click()
        until("move to top", lambda: mocked()["queue"][0] == "Signal Lost")
        row = page.locator("#queue li", has_text="Top of hour")
        row.get_by_role("button", name="Remove").click(); assert len(mocked()["queue"]) == 4
        row.get_by_role("button", name="Remove").click()
        until("remove, after a second click", lambda: "Top of hour" not in mocked()["queue"])
        page.locator("#library").get_by_role("button", name="Preview").first.click()
        until("preview", lambda: page.evaluate("player.currentTime > 0.2")); page.evaluate("stopPreview()")

        expect(button("Next", exact=True)).to_be_disabled()
        button("Take control").click(); expect(button("Next", exact=True)).to_be_enabled()
        button("Next", exact=True).dblclick()
        until("next, once for a double click", lambda: mocked()["log"].count("next 6") == 1)
        expect(page.locator("#now-title")).to_have_text("Signal Lost")
        button("Pause").click(); page.click("#ask button[value=no]"); time.sleep(.3); assert not mocked()["flags"]["paused"]
        button("Pause").click(); page.click("#ask-yes"); until("pause, after asking", lambda: mocked()["flags"]["paused"])
        expect(page.locator("#mode")).to_have_text("Paused"); button("Pause").click()
        until("resume", lambda: not mocked()["flags"]["paused"])
        for name, flag in (("Automation", "automatic"), ("Skip intro", "skip_intro"), ("Loop intro", "loop_intro"), ("Ignore mix out", "ignore_mix_end"), ("Hook", "refrain"), ("Repeat", "repeat"), ("Lock queue", "block")):
            was = mocked()["flags"][flag]; button(name).click(); until(name, lambda: mocked()["flags"][flag] != was)
        expect(button("Lock queue")).to_have_attribute("aria-pressed", "true")
        page.locator("#library").get_by_role("button", name="Add to end").first.click()
        expect(page.locator("#toast")).to_contain_text("queue is locked")
        button("Lock queue").click(); until("unlock", lambda: not mocked()["flags"]["block"])

        page.get_by_role("tab", name="Sound and mic").click()
        button("Listen", exact=True).click(); expect(button("Stop listening")).to_be_visible()
        page.evaluate("""() => { const a = new AnalyserNode(sound.ctx); sound.volume.connect(a); window.heard = () => { const f = new Float32Array(2048); a.getFloatTimeDomainData(f);
            let z = 0; for (let i = 1; i < 2048; i++) z += f[i-1] < 0 && f[i] >= 0; return [Math.max(...f), z * sound.ctx.sampleRate / 2048]; } }""")
        until("listening: the station's 440 Hz tone is heard", lambda: (h := page.evaluate("heard()"))[0] > .05 and 380 < h[1] < 500)
        button("Open microphone").click(); expect(page.locator("#talk")).to_have_text("Talk on air")
        time.sleep(.6); assert mocked()["voice"] == 0; print("ok    an open microphone sends nothing until Talk")
        page.click("#talk"); until("voice goes out", lambda: mocked()["voice"] > 50000)
        expect(page.locator("#mode")).to_have_text("Live"); expect(page.locator("#vu")).not_to_have_css("width", "0px"); shot("talking")
        page.click("#talk"); until("talk stops", lambda: mocked()["log"][-1] == "talk 0")
        time.sleep(.3); v = mocked()["voice"]; time.sleep(.4); assert mocked()["voice"] == v; print("ok    no voice after stopping")
        page.click("#talk"); time.sleep(.3); page.click("#talk-next")
        until("stop talking and play next", lambda: mocked()["log"][-2:] == ["talk 0", "next 3"])
        button("Close microphone").click()

        page.get_by_role("tab", name="Messages").click()
        expect(page.locator("#chat li").first).to_contain_text("Morning <b>all</b>")
        page.fill("#chat-text", "Hello studio"); page.press("#chat-text", "Enter")
        expect(page.locator("#chat .mine")).to_contain_text("Hello studio"); print("ok    messages, shown as plain text")
        # Queue order, over the live link
        order = lambda: mocked()["queue"]
        for t in ("Harbour Lights", "Signal Lost", "Old Reel"): page.locator("#library li", has_text=t).get_by_role("button", name="Add to end").click(); time.sleep(.4)
        q = page.locator("#queue li"); until("three more in the queue", lambda: order()[-3:] == ["Harbour Lights", "Signal Lost", "Old Reel"]); n = len(order()); expect(q).to_have_count(n); expect(q.nth(n - 1)).to_have_attribute("draggable", "true")
        q.nth(n - 1).drag_to(q.nth(n - 3)); until("drag to a new place", lambda: order()[-3:] == ["Old Reel", "Harbour Lights", "Signal Lost"])
        expect(q.nth(n - 1)).to_contain_text("Signal Lost"); page.get_by_role("button", name="Move Harbour Lights down").last.click(); until("move with the buttons", lambda: order()[-3:] == ["Old Reel", "Signal Lost", "Harbour Lights"])
        # Record a voice link: nothing on air while recording
        page.get_by_role("tab", name="Sound and mic").click(); v = mocked()["voice"]; talks = len(mocked()["log"])
        button("Record", exact=True).click(); button("Start recording").click(); expect(page.locator("#voice-note")).to_contain_text("Recording"); time.sleep(1.5); page.locator("#voice-go").click(); expect(page.locator("#voice-audio")).to_be_visible()
        until("recorded about 1.5 s", lambda: 1 < page.evaluate("document.getElementById('voice-audio').duration") < 3); assert len(mocked()["log"]) == talks
        button("Play it next").click(); until("voice link plays next", lambda: order()[0].startswith("Voice ")); assert page.evaluate("sound.stream === null"); print("ok    the microphone is closed again")
        page.get_by_role("tab", name="Station").click(); page.evaluate("scrollTo(0, 0)"); shot("studio")
        page.set_viewport_size(dict(width=390, height=844)); shot("phone")
        assert page.evaluate("document.documentElement.scrollWidth") <= 390; print("ok    fits a phone")
        page.set_viewport_size(dict(width=1440, height=900))
        button("Clear queue").click(); page.click("#ask-yes"); until("clear queue", lambda: mocked()["queue"] == [])
        button("Stop", exact=True).click(); page.click("#ask-yes"); until("stop", lambda: "stop True" in mocked()["log"])

        # Playlists
        lists = lambda: {x["title"]: x for x in mocked()["lists"]}
        names = lambda t: [i["title"].split(" - ")[-1] for i in lists()[t]["items"]]
        see = lambda name: page.get_by_role("tab", name=name, exact=True).click()
        page.locator("#kind").select_option("lists")
        page.locator("#library li", has_text="Breakfast").get_by_role("button", name="Add to end").click()
        until("load a playlist on air", lambda: len(mocked()["queue"]) == 3)
        page.locator("#kind").select_option("breaks"); page.locator("#library").get_by_role("button", name="Add to end").first.click()
        until("commercials on air", lambda: mocked()["queue"][-1] == "BREAK")
        see("Station"); button("Start the news stream").click(); until("run an action set", lambda: mocked()["runs"] == [5])
        button("Encoders on").click(); until("switch on", lambda: mocked()["runs"][-1] == 901); button("Encoders off").click(); expect(page.locator("#ask-text")).to_contain_text("cut off"); page.click("#ask-yes"); until("switch off, after asking", lambda: mocked()["runs"][-1] == 902)
        expect(page.locator("#facts")).to_contain_text("1 of 2 streaming")
        expect(page.locator("#encoders")).to_have_text("1 of 2 encoders")
        see("Playlists"); page.locator("#pl-list").get_by_role("button", name=re.compile("^Breakfast(?! mine)")).click()
        rows = page.locator("#pl-items li"); expect(rows).to_have_count(3); until("open a playlist, reserved", lambda: len(mocked()["locks"]) == 1)
        expect(rows.nth(1)).to_contain_text("06:03:21"); expect(page.locator("#pl-save")).to_be_disabled(); shot("playlists")
        rows.nth(2).get_by_role("button", name="Move up").click()
        rows.nth(0).drag_to(rows.nth(2)); expect(rows.nth(2)).to_contain_text("Harbour Lights")
        rows.nth(0).click(); page.fill("#pick-search", "reel"); page.locator("#pick-list").get_by_role("button", name="Add").click()
        page.click("#pick-random"); page.locator("#random-styles").get_by_text("Rock").click(); page.click("#random-ok")
        page.locator("#pick-kind").select_option("breaks"); page.fill("#pick-search", "09:00"); page.locator("#pick-list").get_by_role("button", name="Add").click()
        rows.nth(4).get_by_role("button", name="Remove").click(); expect(rows).to_have_count(5)
        expect(rows.nth(2)).to_contain_text("Random: Rock")
        page.click("#pl-summary"); page.fill("#pl-start", "07:30"); page.locator("#pl-days").get_by_text("Sun").click(); page.locator("#pl-flags").get_by_text("Loop").click()
        see("On air"); see("Playlists"); expect(rows).to_have_count(5)
        page.click("#pl-fill"); expect(rows.nth(2)).to_contain_text("Drawn from: Rock"); expect(rows.nth(2)).to_contain_text("Signal Lost")
        page.click("#pl-save"); until("reorder, add, fill and save", lambda: names("Breakfast") == ["Signal Lost", "Old Reel", "Signal Lost", "BREAK", "Harbour Lights"])
        b1 = lists()["Breakfast"]; assert (b1["start_minute"], b1["days"][6], b1["nonstop"], b1["rev"]) == (450, False, True, 2), b1
        expect(page.locator("#pl-save")).to_have_text("Saved"); time.sleep(1.8); assert page.evaluate("pl.cur.items.every((i) => i.uid)"); shot("playlist-edited")
        page.locator("#pl-load").select_option("replace"); page.click("#ask-yes"); until("replace the queue", lambda: len(mocked()["queue"]) == 5 and mocked()["queue"][3] == "BREAK")
        mocked("/test/touch", dict(id=b1["id"])); page.fill("#pl-title", "Breakfast mine"); page.click("#pl-save"); page.click("#ask-yes")
        until("changed in RT One meanwhile: both kept", lambda: {"Breakfast", "Breakfast mine (copy)"} <= set(lists()))
        page.locator("#pl-more").select_option("bin"); page.click("#ask-yes"); until("bin", lambda: lists()["Breakfast mine (copy)"]["kind"] == "Trashed")
        page.locator("#pl-more").select_option("delete"); page.click("#ask-yes"); until("delete for good", lambda: "Breakfast mine (copy)" not in lists())
        page.click("#pl-new"); page.click("#pl-save"); expect(page.locator("#toast")).to_contain_text("name first")
        page.fill("#pl-title", "Late"); page.locator("#pl-kind").select_option("scheduled"); page.locator("#pl-list").get_by_role("button", name=re.compile("^Breakfast(?! mine)")).click()
        page.click("#ask button[value=no]"); expect(page.locator("#pl-title")).to_have_value("Late"); page.click("#pl-save"); until("new playlist, not lost by accident", lambda: "Late" in lists())
        mocked("/test/lock", dict(id=b1["id"])); page.locator("#pl-list").get_by_role("button", name=re.compile("^Breakfast(?! mine)")).click()
        expect(page.locator("#pl-note")).to_be_visible(); expect(page.locator("#pl-title")).to_be_disabled(); assert rows.get_by_role("button").count() == 0; print("ok    open by somebody else: view only")

        # Songs
        see("Songs"); expect(page.locator("#so-table tbody tr")).to_have_count(4); shot("songs")
        page.locator("#so-table th button", has_text="Year").click(); expect(page.locator("#so-table tbody tr").first).to_contain_text("Old Reel")
        page.fill("#so-search", "harbour"); expect(page.locator("#so-table tbody tr")).to_have_count(1); page.get_by_role("button", name="Details of Harbour Lights").click()
        expect(page.locator("#sheet-audio")).to_be_visible(); page.get_by_label("Title", exact=True).fill("Harbor Lights"); page.locator("#sheet-fields select").nth(1).select_option("Rock")
        page.get_by_label("Outro starts", exact=False).first.fill("999"); page.click("#sheet-save"); expect(page.locator("#sheet-error")).to_contain_text("outro")
        page.evaluate("document.getElementById('sheet-audio').currentTime = 1.5"); page.get_by_role("button", name="Set outro starts here").click(); shot("song")
        page.click("#sheet-save"); song = lambda: next(x for x in mocked()["songs"] if x["id"] == 1)
        until("song details and cue points", lambda: (song()["title"], song()["genre"], song()["marks"]["outro"]) == ("Harbor Lights", "Rock", 1.5))
        page.fill("#so-search", ""); page.click("#so-upload")
        audio = b"RIFF" + os.urandom(3_000_000)
        page.set_input_files("#up-files", [dict(name="Ana & Co - Été 100%.wav", mimeType="audio/wav", buffer=audio), dict(name="notes.txt", mimeType="text/plain", buffer=b"x"), dict(name="Old Reel.mp3", mimeType="audio/mpeg", buffer=b"x")])
        page.locator("#up-category").select_option("Gold"); page.click("#up-go"); expect(page.locator("#up-list")).to_contain_text("accepts WAV"); expect(page.locator("#up-list")).to_contain_text("Skipped")
        until("upload, named from the file", lambda: any((x["artist"], x["title"], x["category"], x.get("size")) == ("Ana & Co", "Été 100%", "Gold", len(audio)) for x in mocked()["songs"])); page.click("#up-close")
        expect(page.locator("#so-table tbody tr")).to_have_count(5); page.fill("#so-search", "ete 100"); page.get_by_role("button", name="Details of Été 100%").click(); page.click("#sheet-delete"); page.click("#ask-yes")
        until("delete a song", lambda: len(mocked()["songs"]) == 4)
        with page.expect_download() as d: page.click("#so-export")
        assert d.value.suggested_filename.endswith(".csv"); print("ok    export")

        # An untrusted certificate used to cost Chrome the stylesheet in about 1 load of 20
        for _ in range(25):
            other = b.new_context(ignore_https_errors=True).new_page(); lost = []; other.on("requestfailed", lambda r: lost.append(r.url)); other.goto(f"https://localhost:{PORT}/")
            assert other.evaluate("getComputedStyle(document.body).marginTop") == "0px" and not lost, lost; other.context.close()
        print("ok    25 fresh loads, all complete")
        # Cloudflare Access: an ended sign-in redirects every request
        page.route("**/api/air", lambda r: r.fulfill(status=302, headers={"Location": "https://team.cloudflareaccess.com/x"})); expect(page.locator("#offline")).to_contain_text("Cloudflare sign-in has ended"); page.unroute("**/api/air"); expect(page.locator("#offline")).to_be_hidden(); print("ok    says when the Cloudflare sign-in has ended")

        # Help and colours
        see("Help"); expect(page.locator("#guide h1")).to_have_text("User guide"); page.locator("#guide-index").get_by_role("button", name="Playlists", exact=True).click(); expect(page.locator("#guide h2", has_text="Playlists")).to_be_in_viewport(); assert "**" not in page.locator("#guide").inner_text(); shot("help"); print("ok    user guide")
        see("On air"); page.get_by_role("tab", name="Station").click(); button("Ocean").click(); assert page.evaluate("document.documentElement.dataset.look") == "ocean"; page.evaluate("scrollTo(0, 0)"); shot("ocean"); button("Night").click(); assert page.evaluate("document.documentElement.dataset.look") == "night"
        page.select_option("#kind", "songs"); page.fill("#search", ""); expect(page.locator("#library li")).to_have_count(4)
        assert page.evaluate("[...document.querySelectorAll('#library li')].every((r) => r.dataset.tone)") and len(set(page.evaluate("[...document.querySelectorAll('#library li')].map((r) => r.dataset.tone)"))) > 1; print("ok    colours by style, and looks")
        # The RT One window
        see("RT One window"); expect(page.frame_locator("#desk-frame iframe").locator("p")).to_have_text("desk"); until("RT One's own window opens inside", lambda: any(f.title() == "desk up" for f in page.frames if "/desk/" in f.url))
        page.evaluate("mine.version = 'old'; checkVersion()"); expect(page.locator("#newer")).to_be_visible(); page.evaluate("mine.version = ''; checkVersion()"); expect(page.locator("#newer")).to_be_hidden(); print("ok    says when a newer version is ready")

        # Schedule
        see("Schedule"); page.fill("#day", "2027-01-04"); expect(page.locator("#day-name")).to_contain_text("4 January 2027")
        day = page.locator("#day-rows li"); expect(day).to_have_count(6); expect(day.nth(0)).to_contain_text("Every hour"); expect(day.nth(2)).to_contain_text("Breakfast"); shot("schedule")
        page.click("#day-back"); expect(page.locator("#day-rows")).not_to_contain_text("Breakfast"); expect(page.locator("#day-rows")).not_to_contain_text("Jingle hour"); print("ok    schedule by day")
        for v in ("Playlists", "Songs", "Schedule", "RT One window", "Help", "On air"):
            page.set_viewport_size(dict(width=390, height=844)); see(v); assert page.evaluate("document.documentElement.scrollWidth") <= 390, v
        print("ok    every screen fits a phone"); page.set_viewport_size(dict(width=1440, height=900))

        page.reload(); expect(page.locator("#station")).to_have_text("Test FM"); print("ok    still signed in after a reload")
        mocked("/test/live", dict(on=False)); page.reload()
        expect(button("Take control")).to_be_disabled(); assert page.locator("#library").get_by_role("button", name="Add to end").count() == 0
        see("Songs"); assert not page.locator("#so-upload").is_visible(); see("Playlists"); expect(page.locator("#pl-new")).to_be_disabled(); see("On air")
        print("ok    a view-only account can't change anything"); mocked("/test/live", dict(on=True)); page.reload()
        button("Take control").click(); expect(button("Release control")).to_be_visible(); expect(button("Next", exact=True)).to_be_enabled()
        mock.terminate(); mock.wait()
        expect(page.locator("#offline")).to_contain_text("RT One is not answering"); expect(button("Next", exact=True)).to_be_disabled()
        mock = subprocess.Popen([sys.executable, HERE / "mock_rtone.py", crt, key, str(MOCK)])
        expect(page.locator("#offline")).to_be_hidden(timeout=8000); expect(button("Next", exact=True)).to_be_enabled(timeout=15000)
        print("ok    RT One restarts: reconnects by itself")
        page.click("#logout"); expect(page.locator("#login")).to_be_visible(); assert "auth" not in page.evaluate("JSON.stringify(localStorage)")
        assert 1 <= len([f for f in faults if "400" in f]) <= 2, faults  # the refused text file, and at times a hold renewed just as its playlist is deleted
        faults = [f for f in faults if "400" not in f]; assert not faults, faults
        b.close()
    print("\nAll passed")
finally:
    studio.terminate(); mock.terminate()
