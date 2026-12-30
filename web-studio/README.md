# RT One Web Studio

A browser interface for running RT One day to day, on a computer or a phone. It works alongside the desktop window and changes nothing in RT One itself.

- **On air:** current item, countdown, intro and outro, what comes next
- **Playback:** next, pause, stop, automation, skip or loop intro, hook, repeat, lock queue
- **Queue:** play next, remove, clear
- **Library:** search songs and jingles, preview them privately, add them to the queue
- **Sound:** listen to the station, and talk on air from a microphone
- **Messages:** chat with the studio

Playlists, scheduling, commercials and settings are still done in the RT One window.

## Install

Set up RT One with [`deploy/linux-server`](../deploy/linux-server/README.md) first, then:

```
sudo ./04-web-studio.sh
```

In RT One, open **Configuration > Remote control**:

1. Click **Generate** to create the access token.
2. Tick **Enable the remote control server** and keep port 9420.
3. Add a user. To control the station rather than only watch it, the account needs the live broadcasting permission.

Then open `https://<server address>:8443` and sign in as that user.

## How it works

`server.py` (Python standard library only) serves the page and passes `/api/` to RT One's own remote control server on the same machine. RT One checks every sign-in and permission. The browser keeps a session, never the password.

The sound link reuses `live-worker.js` and `worklets.js` from RT One's `web` folder, unchanged.

Optional settings go in `/etc/rtone/studio.env`, for example `STUDIO_PORT=9443` or `STUDIO_RTONE=127.0.0.1:9420`. Restart with `systemctl restart rtone-studio`.

Don't open the port to the internet: use a VPN such as WireGuard or Tailscale.

## Tests

`python3 test/test_studio.py` runs every function in Chrome against `test/mock_rtone.py`, a stand-in for RT One. It needs `pip install playwright` and Chrome.

## Licence

GPL v3, like RT One.
