# RT One

**Français** · [English](#english)

RT One est un automate radio complet pour Windows, Mac et Linux. Il gère la musique, les voix, la publicité et le direct d'une station, 24 h/24. Il est gratuit et libre, sans abonnement ni fonction payante.

[Télécharger](https://www.radiotools.be/rtone/down/) · [Mode d'emploi](https://www.radiotools.be/rtone/wiki/) · [Site](https://www.radiotools.be/rtone/)

> RT One est en version bêta et évolue régulièrement. Essayez-le avant de lui confier votre antenne.

![Écran principal de RT One](https://www.radiotools.be/rtone/img/antenne.webp)

## Fonctions

- **Playlists et modèles d'heure** : programmation par date, jour et heure, génération jusqu'à 100 jours d'avance.
- **Rotation musicale** : délais entre deux passages d'un titre, d'un artiste ou d'un album, priorités, jours et heures autorisés.
- **Mix** : points de mix calculés automatiquement, éditeur multipiste, import depuis la base collective [CueRT](https://cuert.radiotools.be/).
- **Voice track** : enregistrement entre deux titres, calage sur l'intro, baisse automatique de la musique.
- **Événements** : tops horaires, flux externes, enregistreurs et séries d'actions, à l'heure dite ou à la main.
- **Publicité** : annonceurs, campagnes, répartition des spots, séparation des concurrents, rapports de diffusion.
- **Webcast** : plusieurs encodeurs à la fois vers Icecast, Shoutcast et AzuraCast, avec statistiques d'audience.
- **Direct** : cartoucheur, raccourcis clavier et contrôleurs MIDI.
- **Suivi** : pige, relevés de diffusion et quotas, avec export CSV.
- **Agenda et flashs infos** : assemblés automatiquement à partir des annonces en cours de validité.
- **Recherche IA** : infos sur les titres avec Claude, Gemini ou ChatGPT et votre propre clé API.
- **À distance** : depuis un ordinateur avec RT Link, ou depuis le navigateur d'un téléphone.

L'interface existe en français, anglais, espagnol, italien et japonais.

## Installation

| Système | Version | Installation |
| --- | --- | --- |
| Windows | 10 ou 11, 64 bits | Lancez le fichier `.exe`, sans installation |
| Mac | macOS 11 ou plus récent, Apple Silicon ou Intel | Décompressez le `.zip` et glissez RT One dans Applications |
| Linux | Ubuntu 22.04, Debian 12 ou plus récent, 64 bits | Ouvrez le paquet `.deb` |

Prévoyez 4 Go de mémoire, 8 Go de préférence. [ffmpeg](https://ffmpeg.org/download.html) est nécessaire pour le webcast et les enregistrements compressés. Le détail est dans le [mode d'emploi](https://www.radiotools.be/rtone/wiki/installation.html).

**Sur un serveur** : pour faire tourner RT One sans écran ni carte son (serveur, machine virtuelle, conteneur Proxmox) et le piloter depuis un navigateur, suivez le [guide serveur Linux](deploy/linux-server/README.fr.md).

## Compiler

Il faut une version récente de [Rust](https://rustup.rs/) et un compilateur C++ :

- **Windows** : Visual Studio Build Tools, avec les outils C++
- **Mac** : `xcode-select --install`
- **Debian, Ubuntu** : `sudo apt install build-essential pkg-config libasound2-dev`

```
cargo build --release
```

Le programme se trouve ensuite dans `target/release`.

## Vie privée

Une fois par jour, RT One signale à radiotools.be qu'il est utilisé. Il envoie son nom, sa version, le système et si c'est la première fois du mois. Il n'envoie ni identifiant, ni information sur la radio. L'option se coupe dans Configuration > Général, et le code est dans `src/ping.rs`.

## Dans la même famille

- **RT Link** : préparer et présenter ses émissions à distance.
- **RT Voip** : le standard téléphonique pour les appels des auditeurs.

## Contribuer et soutenir

Un problème ou une idée ? Ouvrez une *issue* en indiquant votre système et la version de RT One. Vous pouvez aussi [offrir un café](https://ko-fi.com/mrmazure).

## Licence

[GPL v3](LICENSE). Les polices, les icônes et les bibliothèques incluses gardent leur propre licence.

---

## English

RT One is a complete radio automation system for Windows, Mac and Linux. It runs a station's music, voice tracks, commercials and live shows around the clock. It is free and open source, with no subscription and no paid features.

[Download](https://www.radiotools.be/rtone/down/) · [User guide](https://www.radiotools.be/rtone/wiki/en/) · [Website](https://www.radiotools.be/rtone/)

> RT One is in beta and updated regularly. Try it out before trusting it with your station.

### Features

- **Playlists and clocks**: scheduling by date, day and time, generated up to 100 days ahead.
- **Music rotation**: title, artist and album separation, priorities, allowed days and hours.
- **Mixing**: automatic cue points, multitrack editor, import from the [CueRT](https://cuert.radiotools.be/) community database.
- **Voice tracking**: record between two songs, timed to the intro, with automatic ducking.
- **Events**: time signals, external streams, recorders and action sets, scheduled or manual.
- **Commercials**: advertisers, campaigns, spot placement, competitor separation, airplay reports.
- **Streaming**: several encoders at once to Icecast, Shoutcast and AzuraCast, with audience statistics.
- **Live**: cartwall, keyboard shortcuts and MIDI controllers.
- **Compliance**: logger, playout reports and airplay quotas, with CSV export.
- **What's on and news**: bulletins assembled automatically from the items currently valid.
- **AI research**: song facts from Claude, Gemini or ChatGPT, using your own API key.
- **Remote**: from a computer with RT Link, or from a phone's browser.

The interface is available in English, French, Spanish, Italian and Japanese.

### Installation

| System | Version | How to install |
| --- | --- | --- |
| Windows | 10 or 11, 64-bit | Run the `.exe` file, no setup needed |
| Mac | macOS 11 or later, Apple Silicon or Intel | Unzip and drag RT One to Applications |
| Linux | Ubuntu 22.04, Debian 12 or later, 64-bit | Open the `.deb` package |

You need 4 GB of memory, preferably 8 GB. [ffmpeg](https://ffmpeg.org/download.html) is required for streaming and compressed recordings. See the [user guide](https://www.radiotools.be/rtone/wiki/en/installation.html) for details.

**On a server**: to run RT One without a screen or sound card (server, virtual machine, Proxmox container) and operate it from a browser, follow the [Linux server guide](deploy/linux-server/README.md).

### Building

You need a recent version of [Rust](https://rustup.rs/) and a C++ compiler:

- **Windows**: Visual Studio Build Tools, with the C++ tools
- **Mac**: `xcode-select --install`
- **Debian, Ubuntu**: `sudo apt install build-essential pkg-config libasound2-dev`

```
cargo build --release
```

The program is then in `target/release`.

### Privacy

Once a day, RT One tells radiotools.be that it is in use. It sends its name, its version, the system and whether this is the first time this month. It sends no identifier and nothing about the station. You can turn this off in Configuration > General, and the code is in `src/ping.rs`.

### Related programs

- **RT Link**: prepare and present shows remotely.
- **RT Voip**: the phone switchboard for listeners' calls.

### Contributing and support

Found a problem or have an idea? Open an issue with your system and RT One version. You can also [buy me a coffee](https://ko-fi.com/mrmazure).

### License

[GPL v3](LICENSE). Bundled fonts, icons and libraries keep their own licenses.
