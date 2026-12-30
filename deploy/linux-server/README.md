# RT One on a Linux server

[Français](README.fr.md) · **English**

RT One is a desktop program: it needs a screen and a sound card. These scripts supply virtual ones, so it can run around the clock on a server, a virtual machine or a container, and be operated from a browser.

Tested with RT One 1.0 on Debian 13, in an unprivileged Proxmox LXC container.

## What you need

- 64-bit x86 (amd64) and Debian 13, with root access
- 4 CPU cores recommended: with no graphics card, drawing the screen takes about one
- 4 GB of memory, preferably 8 GB
- 10 GB of disk, plus your music

## Install

```
sudo apt install git curl
git clone https://github.com/mrmazure/RT-One
cd RT-One/deploy/linux-server
sudo ./00-fetch-package.sh
sudo ./01-install.sh
sudo ./02-services.sh
sudo passwd rtone
sudo ./03-verify.sh
```

| Script | What it does |
| --- | --- |
| `00-fetch-package.sh` | Downloads the official `.deb` and lists its contents |
| `01-install.sh` | Installs RT One, ffmpeg, the virtual screen and sound, and creates the `rtone` account |
| `02-services.sh` | Creates and starts the services. Safe to run again |
| `03-verify.sh` | Checks that everything works and shows the address to open |
| `05-encoders.sh` | Optional: streams to Icecast. Asks for the password, tests it, and checks the sound arrives |
| `99-uninstall.sh` | Removes RT One and its services, but keeps your data |

Then open `https://<server address>:6080/vnc.html` and sign in as `rtone`, with the password you chose. The browser warns about the certificate because the server made it itself.

RT One starts in French: change it in **Configuration › Général › Langue / Language**, then click **Sauver**.

## Creating a Proxmox container

Run this on the Proxmox host. Replace the number, the storages and the template name with your own (`pveam list local` shows the templates).

```
pct create 200 local:vztmpl/debian-13-standard_13.1-2_amd64.tar.zst \
  --hostname radio --unprivileged 1 --features nesting=1 \
  --cores 4 --memory 4096 --swap 2048 --rootfs local-lvm:50 \
  --net0 name=eth0,bridge=vmbr0,ip=dhcp --onboot 1
pct start 200
pct enter 200
```

RT One schedules by the server's clock. Set the time zone before you start: `timedatectl set-timezone Europe/London`.

## Getting the sound out

The virtual output is not connected to any speaker. To broadcast, run `sudo ./05-encoders.sh HOST:PORT/MOUNT` for Icecast (several servers can be listed), or add any kind of encoder in **Configuration › Encoders**. You won't hear RT One through the browser page.

There is only one virtual output, so cueing is heard on air. For cueing or voice tracking, use RT Link from another computer.

## Day to day

| Task | Command |
| --- | --- |
| Restart RT One | `systemctl restart rtone` |
| Read the logs | `journalctl -u 'rtone*' -n 100` |
| Change the screen size or port | edit `/etc/rtone/env`, then `systemctl restart rtone-display rtone rtone-web` |
| Update RT One | run `00` and `01` again with the new version, e.g. `sudo RTONE_VERSION=1.1 ./01-install.sh`, then `02` |

Closing the RT One window restarts it after a few seconds. To stop it, use `systemctl stop rtone`.

Your database, settings and recordings are in `/home/rtone/.local/share/rt-one`. Include that folder in your backups.

## Security

- Don't open port 6080 to the internet. Use a VPN such as WireGuard or Tailscale.
- The VNC server itself only accepts connections from the server.
- A server has no system keyring, so RT One stores encoder and FTP passwords unencrypted in its data folder. Restrict access to the server and its backups.
- To use your own certificate, replace `/etc/rtone/web.crt` and `/etc/rtone/web.key`, then run `systemctl restart rtone-web`.

## Troubleshooting

| Problem | Cause and fix |
| --- | --- |
| The sign-in is refused | The `rtone` account has no password yet: `passwd rtone` |
| High CPU use | Check that `LP_NUM_THREADS=1` is in `/etc/rtone/env`, or choose a smaller screen size |
| "File not found" errors in the log | The demo database points to songs that aren't on your server. Add your own |
| Music on a network drive isn't visible | Mount it on the server, readable by the `rtone` account. For an unprivileged container, mount it on the Proxmox host and pass it in with `pct set 200 --mp0 /mnt/music,mp=/mnt/music,ro=1` |
