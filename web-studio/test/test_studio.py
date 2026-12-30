#!/usr/bin/env python3
"""Runs the studio in a real browser against mock_rtone.py. Needs: pip install playwright, and Chrome."""
import json, os, socket, ssl, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

HERE = Path(__file__).resolve().parent
PORT, MOCK = 18443, 19420
SHOTS = os.environ.get("SHOTS")
tmp = tempfile.mkdtemp()
crt, key = f"{tmp}/c", f"{tmp}/k"
subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=localhost", "-keyout", key, "-out", crt], check=True, capture_output=True)
env = dict(os.environ, STUDIO_PORT=str(PORT), STUDIO_BIND="127.0.0.1", STUDIO_CERT=crt, STUDIO_KEY=key, STUDIO_RTONE=f"127.0.0.1:{MOCK}")
studio = subprocess.Popen([sys.executable, HERE.parent / "server.py"], env=env)
mock = subprocess.Popen([sys.executable, HERE / "mock_rtone.py", crt, key, str(MOCK)])
loose = ssl._create_unverified_context()
URL = f"https://localhost:{PORT}"


def raw(data, tls=True):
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
    for bad in ("/../server.py", "/server.py", "/%2e%2e/server.py", "/test/state", "//etc/passwd"):
        assert " 404 " in raw(f"GET {bad} HTTP/1.1\r\nHost: a\r\n\r\n".encode()), bad
    assert " 405 " in raw(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\n\r\n")
    assert " 401 " in raw(b"GET /api/me HTTP/1.1\r\nHost: a\r\n\r\n")
    assert " 400 " in raw(b"nonsense\r\n\r\n")
    print("ok    server: redirect, unknown paths, methods, proxy")

    with sync_playwright() as p:
        b = p.chromium.launch(channel="chrome", args=["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required"])
        ctx = b.new_context(ignore_https_errors=True, viewport=dict(width=1440, height=900))
        page = ctx.new_page()
        faults = []
        page.on("pageerror", lambda e: faults.append(str(e)))
        page.on("console", lambda m: faults.append(m.text) if m.type == "error" and "401" not in m.text and "409" not in m.text and "502" not in m.text else None)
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
        page.get_by_role("tab", name="Library").click(); shot("studio")
        page.set_viewport_size(dict(width=390, height=844)); shot("phone")
        assert page.evaluate("document.documentElement.scrollWidth") <= 390; print("ok    fits a phone")
        page.set_viewport_size(dict(width=1440, height=900))
        button("Clear queue").click(); page.click("#ask-yes"); until("clear queue", lambda: mocked()["queue"] == [])
        button("Stop", exact=True).click(); page.click("#ask-yes"); until("stop", lambda: "stop True" in mocked()["log"])

        page.reload(); expect(page.locator("#station")).to_have_text("Test FM"); print("ok    still signed in after a reload")
        mocked("/test/live", dict(on=False)); page.reload()
        expect(button("Take control")).to_be_disabled(); assert page.locator("#library").get_by_role("button", name="Add to end").count() == 0
        print("ok    a view-only account can't change anything"); mocked("/test/live", dict(on=True)); page.reload()
        button("Take control").click(); expect(button("Release control")).to_be_visible(); expect(button("Next", exact=True)).to_be_enabled()
        mock.terminate(); mock.wait()
        expect(page.locator("#offline")).to_contain_text("RT One is not answering"); expect(button("Next", exact=True)).to_be_disabled()
        mock = subprocess.Popen([sys.executable, HERE / "mock_rtone.py", crt, key, str(MOCK)])
        expect(page.locator("#offline")).to_be_hidden(timeout=8000); expect(button("Next", exact=True)).to_be_enabled(timeout=15000)
        print("ok    RT One restarts: reconnects by itself")
        page.click("#logout"); expect(page.locator("#login")).to_be_visible(); assert "auth" not in page.evaluate("JSON.stringify(localStorage)")
        assert not faults, faults
        b.close()
    print("\nAll passed")
finally:
    studio.terminate(); mock.terminate()
