# RT One Web Studio

A browser interface for running RT One day to day, on a computer or a phone. It works alongside the desktop window and changes nothing in RT One itself.

- **On air:** current item, countdown, playback controls, the queue (drag it into any order), loading playlists and commercials, encoder status, switches for encoders, commercials, scheduled playlists and events (see below), your own action sets
- **Sound:** listen to the station, talk on air from a microphone, and record a voice link for the queue or a playlist
- **Playlists:** create, edit, reorder and copy playlists and templates; days, dates, start time and options; random slots filled by RT One's rotation rules; a bin
- **Songs:** search and sort, upload, edit details and cue points, delete, export as CSV
- **Schedule:** the playlists, commercials and events due on any day
- **News:** short links about the artists being played, written by a model on your own network (optional, see below)
- **RT One window:** the complete desktop program inside the same page, through noVNC. It asks for the server account's own password
- **Messages:** chat with the studio

What each person can do follows the permissions of their account in RT One. RT One's remote interface doesn't allow commercials, events, encoders, the cart wall, the mix editor or settings to be edited, so those are done in the RT One window tab.

RT One's server replies in French whatever language its window uses. `static/english.js` puts those replies into English.

The [user guide](static/guide.md) covers day-to-day use. The studio shows it under **Help**.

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

## Switches (optional)

```
sudo ./07-actions.sh
```

This adds eight action sets named "Studio: … on" and "… off" to RT One, which the web studio shows as switches. RT One restarts, so the output stops for a few seconds. The previous settings are kept beside the originals, ending in `.before-actions`.

## From anywhere, through Cloudflare (optional)

This gives the studio an address such as `https://radio.example.com` with a normal certificate, without opening a port. The domain must use Cloudflare.

**With a tunnel you already have:** in the Cloudflare dashboard, open the tunnel and add a route of the type **Published application**. Cloudflare then makes the DNS record itself.

- Service type **HTTPS**, address `10.0.0.5:8443` (this server, as the tunnel's machine sees it).
- Switch on **No TLS Verify**, because the server made its own certificate. The type HTTP doesn't work.

Anybody can then open the sign-in page, so use strong passwords in RT One. Two protections apply to visitors who come through Cloudflare: 15 wrong passwords in ten minutes block that visitor, and the RT One window is hidden, because it has only a short VNC password. `STUDIO_DESK_OUTSIDE=1` in `/etc/rtone/studio.env` shows it anyway. Do that only behind Cloudflare Access.

**With a tunnel of its own and a Cloudflare sign-in in front (stricter):** under **Zero Trust > Access controls > Applications**, make a **Self-hosted and private** application for the address, with a policy that allows the right email addresses. Then run the script and open the link it shows:

```
sudo ./08-tunnel.sh radio.example.com
```

It refuses to go live without that sign-in. To take it offline: `systemctl disable --now rtone-tunnel`.

Cloudflare's Free and Pro plans refuse uploads over 100 MB. The local address has no such limit, and it keeps working if the internet is down.

## News assistant (optional)

```
sudo OLLAMA=http://192.168.1.20:11434 ./06-news.sh
```

It follows the queue, gathers notes about each artist from Wikipedia, news and social media, and has your own [Ollama](https://ollama.com) model write a link. Each link is checked against its sources, approved by a person if you want that, read by an AI voice on the server, and played after the song. Everything is set in the **News** screen: instructions, model, approval, voice, sources and how often.

- Turn it on from an account that may edit news and go live. It then works as that account.
- A warning appears when a link contains a name or number that isn't in its sources, touches a sensitive subject, copies a source, or rests only on social media. The checks help, but they don't replace listening: a model can still get facts wrong. Keep approval on until you trust it.
- Social posts are used for mood only, and nobody is named. X, Facebook, Instagram, TikTok and Reddit don't allow this kind of access without an agreement.
- Without a graphics card, expect a link to take from half a minute to several minutes. A model that Ollama has already loaded is used as it is, so other programs sharing it aren't disturbed.
- With the voice switched off, approved links are scripts for a presenter to read.

Voices: [Piper](https://github.com/OHF-Voice/piper1-gpl) `cori` (Hi-Fi TTS dataset, NVIDIA; voice of Cori Samuel, LibriVox) and `alba` (University of Edinburgh), both CC BY 4.0.

## How it works

`server.py` (Python standard library only) serves the page and passes `/api/` to RT One's own remote control server on the same machine. RT One checks every sign-in and permission. The browser keeps a session, never the password.

The sound link reuses `live-worker.js` and `worklets.js` from RT One's `web` folder. `worklets.js` is unchanged; the additions to `live-worker.js`, for reordering the queue, are marked `web studio`.

`/desk/` serves Debian's own noVNC files and passes its connection to the RT One window on this machine (port 6080, or `RTONE_PORT` in `studio.env`).

Optional settings go in `/etc/rtone/studio.env`, for example `STUDIO_PORT=9443` or `STUDIO_RTONE=127.0.0.1:9420`. Restart with `systemctl restart rtone-studio`.

Don't open the port to the internet: use a VPN such as WireGuard or Tailscale, or the Cloudflare Tunnel above.

## Tests

`python3 test/test_studio.py` runs every function in Chrome against `test/mock_rtone.py`, a stand-in for RT One. `python3 test/test_news.py` does the same for the news assistant. They need `pip install playwright`, Chrome and ffmpeg.

## Licence

GPL v3, like RT One.
