#!/usr/bin/env python3
"""RT One Web Studio: serves the studio page over HTTPS and passes /api/ on to RT One.

Standard library only. Settings come from the environment:
  STUDIO_PORT      port to listen on (8443)
  STUDIO_BIND      address to listen on (0.0.0.0)
  STUDIO_CERT/KEY  certificate and key (/etc/rtone/web.crt, /etc/rtone/web.key)
  STUDIO_RTONE     RT One's remote control server (127.0.0.1:9420)
  STUDIO_NOVNC     noVNC's folder, to show the RT One window in the studio (/usr/share/novnc)
  RTONE_PORT       the port of that window's own page on this machine (6080)
  STUDIO_DESK_OUTSIDE  1 shows the RT One window through Cloudflare too; it only has a VNC password (off)
  NEWS_PORT        the news assistant on this machine, if installed (8445)
"""
import asyncio
import base64
import hashlib
import json
import os
import re
import signal
import socket
import ssl
import sys
import time
from pathlib import Path

STATIC = Path(__file__).resolve().parent / "static"
NOVNC = Path(os.environ.get("STUDIO_NOVNC", "/usr/share/novnc"))
TYPES = {".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8", ".svg": "image/svg+xml", ".md": "text/plain; charset=utf-8"}
DESK_TYPES = {**TYPES, ".json": "application/json", ".png": "image/png", ".ico": "image/x-icon", ".mp3": "audio/mpeg", ".oga": "audio/ogg", ".woff": "font/woff", ".ttf": "font/ttf"}
HEAD_LIMIT = 64 * 1024
CSP = ("default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; img-src 'self'; "
       "connect-src 'self' wss:; frame-src 'self'; media-src blob: data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
# noVNC, Debian's own copy, shown inside the studio. It has a login of its own.
DESK_CSP = ("default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; "
            "connect-src 'self' wss:; media-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'")
SECURITY = {
    "Content-Security-Policy": CSP,
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
    "Permissions-Policy": "microphone=(self), camera=(), geolocation=()",
}
REASONS = {200: "OK", 301: "Moved Permanently", 304: "Not Modified", 400: "Bad Request", 404: "Not Found", 405: "Method Not Allowed", 502: "Bad Gateway"}

BIND = os.environ.get("STUDIO_BIND", "0.0.0.0")
PORT = int(os.environ.get("STUDIO_PORT", "8443"))
CERT = os.environ.get("STUDIO_CERT", "/etc/rtone/web.crt")
KEY = os.environ.get("STUDIO_KEY", "/etc/rtone/web.key")
RT_HOST, _, _port = os.environ.get("STUDIO_RTONE", "127.0.0.1:9420").rpartition(":")
RT_PORT = int(_port)
DESK_PORT = int(os.environ.get("RTONE_PORT", "6080"))
DESK_OUTSIDE = os.environ.get("STUDIO_DESK_OUTSIDE") == "1"
NEWS_PORT = int(os.environ.get("NEWS_PORT", "8445"))

# RT One signs its own certificate. On this machine's loopback there is nobody in between.
UPSTREAM_TLS = ssl.create_default_context()
UPSTREAM_TLS.check_hostname = False
UPSTREAM_TLS.verify_mode = ssl.CERT_NONE


PAGE_CSP = {}


def one_page(files):
    """The page with its style and scripts inside, so it arrives whole or not at all.

    With a certificate the browser doesn't trust, Chrome approves every new connection again and gives up on a file
    after some 30 tries. Loading a dozen files at once made it drop the stylesheet now and then."""
    html = files["/index.html"][0].decode()
    names = re.findall(r'<script src="(/[a-z.-]+)"></script>\n', html)
    code = "\n".join(files[n][0].decode().replace("'use strict';\n", "", 1) for n in names)
    code = "'use strict';\n" + code
    style = files["/studio.css"][0].decode()
    if "</script" in code.lower() or "</style" in style.lower():
        raise SystemExit("a script or style can't be placed in the page")
    tag = lambda t: "'sha256-" + base64.b64encode(hashlib.sha256(t.encode()).digest()).decode() + "'"
    html = re.sub(r'\s*<script src="/[a-z.-]+"></script>', "", html)
    html = html.replace('<link rel="stylesheet" href="/studio.css">', f"<style>{style}</style>").replace("</body>", f"<script data-cfasync=\"false\">{code}</script>\n</body>")
    return html.encode(), (tag(style), tag(code))


def load_static():
    """Only files found here at start-up can be served, whatever path is asked for."""
    files = {f"/{p.name}": (p.read_bytes(), TYPES[p.suffix]) for p in STATIC.iterdir() if p.suffix in TYPES}
    page, inline = one_page(files)
    files["/"] = files["/index.html"] = (page, TYPES[".html"])
    PAGE_CSP["Content-Security-Policy"] = CSP.replace("script-src 'self'", f"script-src 'self' {inline[1]}").replace("style-src 'self'", f"style-src 'self' {inline[0]}")
    if NOVNC.is_dir():
        for p in NOVNC.rglob("*"):
            if p.is_file() and p.suffix in DESK_TYPES:
                files[f"/desk/{p.relative_to(NOVNC)}"] = (p.read_bytes(), DESK_TYPES[p.suffix])
    return files


FILES = load_static()
# Lets an open page notice that a newer one is installed.
VERSION = hashlib.sha256(b"".join(FILES[k][0] for k in sorted(FILES) if not k.startswith("/desk/"))).hexdigest()[:16]


def response(code, body=b"", kind="text/plain; charset=utf-8", extra=None, head_only=False, keep=False):
    headers = {"Content-Type": kind, "Content-Length": len(body), "Cache-Control": "no-cache, no-transform", "Connection": "keep-alive" if keep else "close", **SECURITY, **(extra or {})}
    lines = [f"HTTP/1.1 {code} {REASONS.get(code, '')}"] + [f"{k}: {v}" for k, v in headers.items()]
    return "\r\n".join(lines).encode() + b"\r\n\r\n" + (b"" if head_only else body)


def problem(code, text):
    return response(code, json.dumps({"error": text}).encode(), "application/json")


def parse_head(raw):
    first, *rest = raw.decode("latin-1").split("\r\n")
    headers = []
    for line in rest:
        if line:
            name, sep, value = line.partition(":")
            if not sep or not name or name != name.strip():
                raise ValueError("bad header")
            headers.append((name, value.strip()))
    return first, headers


def value(headers, name):
    return next((v for k, v in headers if k.lower() == name), "")


def body_length(headers):
    """The length of a request's body, or None when it isn't known beforehand."""
    if value(headers, "transfer-encoding"):
        return None
    sizes = {v for k, v in headers if k.lower() == "content-length"}
    if not sizes:
        return 0
    if len(sizes) > 1 or not next(iter(sizes)).isdigit():
        raise ValueError("bad length")
    return int(sizes.pop())


async def send_body(reader, writer, left):
    """Passes on one request's body and no more: the next request follows on the same connection."""
    if left is None:
        return await pump(reader, writer)
    while left:
        data = await reader.read(min(left, 65536))
        if not data:
            raise OSError("the browser went away")
        writer.write(data)
        left -= len(data)
        await writer.drain()


# Requests that came in through Cloudflare carry the visitor's address. Wrong passwords are counted for each, so that a
# stranger is stopped here and doesn't make RT One lock everybody out.
WRONG = {}
WRONG_MAX, WRONG_TIME = 15, 600


def blocked(who):
    seen = [t for t in WRONG.get(who, ()) if t > time.monotonic() - WRONG_TIME]
    if seen:
        WRONG[who] = seen
    else:
        WRONG.pop(who, None)
    return len(seen) >= WRONG_MAX


async def pump(src, dst):
    while data := await src.read(65536):
        dst.write(data)
        await dst.drain()


async def proxy(first, headers, reader, writer, news=False, desk=False, keep=False):
    """True when the connection can carry another request. One request, one connection to RT One, its screen, or the news assistant. WebSockets are passed through untouched."""
    socket_up = value(headers, "upgrade").lower() == "websocket"
    try:
        link = asyncio.open_connection("127.0.0.1", NEWS_PORT, limit=HEAD_LIMIT) if news else asyncio.open_connection(
            "127.0.0.1" if desk else RT_HOST, DESK_PORT if desk else RT_PORT, ssl=UPSTREAM_TLS, server_hostname="localhost", limit=HEAD_LIMIT)
        up_reader, up_writer = await asyncio.wait_for(link, 5)
    except (OSError, asyncio.TimeoutError):
        if news:
            writer.write(problem(502, "The news assistant isn't running. Install it with 06-news.sh."))
            return
        writer.write(problem(502, "RT One is not answering. Check that it is running and that its remote control server is on "
                                  "(Configuration > Remote control)."))
        return
    sending = None
    size = body_length(headers)
    try:
        kept = headers if socket_up else [(k, v) for k, v in headers if k.lower() not in ("connection", "keep-alive")] + [("Connection", "close")]
        up_writer.write((first + "\r\n" + "".join(f"{k}: {v}\r\n" for k, v in kept) + "\r\n").encode("latin-1"))
        await up_writer.drain()
        sending = asyncio.create_task(pump(reader, up_writer) if socket_up else send_body(reader, up_writer, size))
        if socket_up:
            receiving = asyncio.create_task(pump(up_reader, writer))
            await asyncio.wait({sending, receiving}, return_when=asyncio.FIRST_COMPLETED)
            receiving.cancel()
            await asyncio.gather(receiving, return_exceptions=True)
            return
        while True:
            raw = await asyncio.wait_for(up_reader.readuntil(b"\r\n\r\n"), 200 if news else 60)
            status, back = parse_head(raw[:-4])
            code = int(status.split(" ", 2)[1])
            if code >= 200:
                break
            writer.write(raw)  # 100 Continue
        length = value(back, "content-length")
        empty = first.startswith("HEAD ") or code in (204, 304)
        # Kept open only if both sides know where this exchange ended.
        keep = keep and size is not None and (empty or (length.isdigit() and not value(back, "transfer-encoding")))
        if code == 401 and value(headers, "cf-connecting-ip"):
            WRONG.setdefault(value(headers, "cf-connecting-ip"), []).append(time.monotonic())
        back = [(k, v) for k, v in back if k.lower() not in ("connection", "keep-alive")] + [("Connection", "keep-alive" if keep else "close")]
        writer.write((status + "\r\n" + "".join(f"{k}: {v}\r\n" for k, v in back) + "\r\n").encode("latin-1"))
        if empty:
            return keep and sending.done()
        if length and not value(back, "transfer-encoding"):
            left = int(length)
            while left and (data := await up_reader.read(min(left, 65536))):
                writer.write(data)
                left -= len(data)
                await writer.drain()
            keep = keep and not left
        else:
            await pump(up_reader, writer)
        await writer.drain()
        return keep and sending.done() and not sending.exception()
    finally:
        if sending:
            sending.cancel()
            await asyncio.gather(sending, return_exceptions=True)
        up_writer.close()


async def serve(reader, writer, secure):
    try:
        wait = 15
        while await answer(await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), wait), reader, writer, secure):
            await writer.drain()
            wait = 120  # longer than cloudflared keeps a spare connection
        await writer.drain()
    except (ValueError, IndexError, asyncio.LimitOverrunError):
        writer.write(response(400, b"Bad request"))
    except (OSError, asyncio.IncompleteReadError, asyncio.TimeoutError):
        pass
    finally:
        writer.close()


async def answer(raw, reader, writer, secure):
    """Answers one request. True when the connection stays open for the next."""
    first, headers = parse_head(raw[:-4])
    method, target, version = first.split(" ")
    if not version.startswith("HTTP/1.") or not target.startswith("/"):
        raise ValueError("bad request")
    path = target.split("?", 1)[0]
    outside = value(headers, "cf-connecting-ip")
    keep = version == "HTTP/1.1" and "close" not in value(headers, "connection").lower()
    if not secure:
        # Typed without https:// : same address, secured. Only a plain host is echoed back.
        host = value(headers, "host")
        if not host or not all(c.isalnum() or c in ".-:[]" for c in host):
            raise ValueError("bad host")
        if outside:
            writer.write(response(502, b"In Cloudflare, set this service's type to HTTPS, with No TLS Verify switched on."))
        else:
            writer.write(response(301, extra={"Location": f"https://{host}{target}"}))
        return False
    if target.startswith(("/api/", "/news/")):
        if outside and blocked(outside):
            writer.write(problem(429, "Too many wrong passwords. Wait ten minutes, then try again."))
            return False
        return await proxy(first, headers, reader, writer, news=target.startswith("/news/"), keep=keep)
    desk = path.startswith("/desk/")
    if desk and outside and not DESK_OUTSIDE:
        writer.write(response(404, b"The RT One window is only available on the station's own network."))
        return False
    if target == "/desk/ws" and value(headers, "upgrade").lower() == "websocket":
        await proxy("GET /websockify HTTP/1.1", headers, reader, writer, desk=True)
        return False
    keep = keep and body_length(headers) == 0
    if target == "/version":
        about = {"version": VERSION, "desk": "/desk/vnc.html" in FILES and (DESK_OUTSIDE or not outside)}
        writer.write(response(200, json.dumps(about).encode(), "application/json", keep=keep))
    elif method not in ("GET", "HEAD"):
        writer.write(problem(405, "Not allowed"))
        return False
    else:
        body, kind = FILES.get(path, (None, None))
        extra = {"Content-Security-Policy": DESK_CSP} if desk else PAGE_CSP if path in ("/", "/index.html") else None
        writer.write(response(200, body, kind, extra, head_only=method == "HEAD", keep=keep) if body is not None else response(404, b"Not found", keep=keep, head_only=method == "HEAD"))
    return keep


async def welcome(sock, tls):
    """http:// and https:// arrive on the same port: the first byte tells them apart."""
    loop = asyncio.get_running_loop()
    try:
        sock.setblocking(False)
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        for _ in range(100):
            try:
                first = sock.recv(1, socket.MSG_PEEK)
                break
            except BlockingIOError:
                await asyncio.sleep(0.05)
        else:
            first = b""
        if not first:
            sock.close()
            return
        secure = first == b"\x16"
        reader = asyncio.StreamReader(limit=HEAD_LIMIT)
        protocol = asyncio.StreamReaderProtocol(reader, lambda r, w: serve(r, w, secure))
        extra = {"ssl": tls, "ssl_handshake_timeout": 10} if secure else {}
        await loop.connect_accepted_socket(lambda: protocol, sock, **extra)
    except (OSError, ConnectionError):
        sock.close()


async def main():
    tls = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
    tls.load_cert_chain(CERT, KEY)
    listener = socket.create_server((BIND, PORT), backlog=128)
    listener.setblocking(False)
    loop = asyncio.get_running_loop()
    # A browser refusing the certificate is normal and not worth a stack trace.
    loop.set_exception_handler(lambda lo, c: None if isinstance(c.get("exception"), OSError) else lo.default_exception_handler(c))
    loop.add_signal_handler(signal.SIGTERM, sys.exit, 0)
    print(f"RT One Web Studio on https://{BIND}:{PORT}, RT One at {RT_HOST}:{RT_PORT}", flush=True)
    tasks = set()
    while True:
        sock, _ = await loop.sock_accept(listener)
        task = asyncio.create_task(welcome(sock, tls))
        tasks.add(task)
        task.add_done_callback(tasks.discard)


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        pass
