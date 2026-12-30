# RT One Web Studio

A browser interface for running RT One day to day, on a computer or a phone. It works alongside the desktop window and changes nothing in RT One itself.

- **On air:** current item, countdown, playback controls, the queue, loading playlists and commercials, action sets, encoder status
- **Sound:** listen to the station, and talk on air from a microphone
- **Playlists:** create, edit, reorder and copy playlists and templates; days, dates, start time and options; random slots filled by RT One's rotation rules; a bin
- **Songs:** search and sort, upload, edit details and cue points, delete, export as CSV
- **Schedule:** the playlists, commercials and events due on any day
- **Messages:** chat with the studio

What each person can do follows the permissions of their account in RT One. RT One's remote interface doesn't allow commercials, events, encoders, the cart wall, the mix editor or settings to be changed, so those stay in the RT One window.

## Install

Set up RT One with [`deploy/linux-server`](../deploy/linux-server/README.md) first, then:

```
sudo ./04-web-studio.sh
```

In RT One, open **Configuration > Remote control**:

1. Click **Generate** to create the access token.
2. Tick **Enable the remote control server** and keep port 9420.
3. Add a user and choose its permissions. Playlists and songs have their own. Controlling what is on air needs the live broadcasting permission.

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
