# RT One sur un serveur Linux

**Français** · [English](README.md)

RT One est un programme de bureau : il lui faut un écran et une carte son. Ces scripts en fournissent des virtuels, pour qu'il tourne 24 h/24 sur un serveur, une machine virtuelle ou un conteneur, et se pilote depuis un navigateur.

Testé avec RT One 1.0 sous Debian 13, dans un conteneur LXC Proxmox non privilégié.

## Ce qu'il faut

- Un système x86 64 bits (amd64) sous Debian 13, avec un accès root
- 4 cœurs conseillés : sans carte graphique, l'affichage en occupe environ un
- 4 Go de mémoire, 8 Go de préférence
- 10 Go de disque, plus votre musique

## Installer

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

| Script | Rôle |
| --- | --- |
| `00-fetch-package.sh` | Télécharge le `.deb` officiel et affiche son contenu |
| `01-install.sh` | Installe RT One, ffmpeg, l'écran et le son virtuels, et crée le compte `rtone` |
| `02-services.sh` | Crée et démarre les services. Peut être relancé sans risque |
| `03-verify.sh` | Vérifie que tout fonctionne et affiche l'adresse à ouvrir |
| `05-encoders.sh` | Facultatif : diffuse vers Icecast. Demande le mot de passe, le teste et vérifie que le son arrive |
| `99-uninstall.sh` | Retire RT One et ses services, mais garde vos données |

Ouvrez ensuite `https://<adresse du serveur>:6080/vnc.html` et connectez-vous avec le compte `rtone` et le mot de passe choisi. Le navigateur signale le certificat, car le serveur l'a créé lui-même.

## Créer un conteneur Proxmox

À lancer sur l'hôte Proxmox. Remplacez le numéro, les stockages et le nom du modèle par les vôtres (`pveam list local` affiche les modèles).

```
pct create 200 local:vztmpl/debian-13-standard_13.1-2_amd64.tar.zst \
  --hostname radio --unprivileged 1 --features nesting=1 \
  --cores 4 --memory 4096 --swap 2048 --rootfs local-lvm:50 \
  --net0 name=eth0,bridge=vmbr0,ip=dhcp --onboot 1
pct start 200
pct enter 200
```

RT One programme à l'heure du serveur. Réglez le fuseau avant de commencer : `timedatectl set-timezone Europe/Paris`.

## Sortir le son

La sortie virtuelle n'est reliée à aucun haut-parleur. Pour diffuser, lancez `sudo ./05-encoders.sh HOTE:PORT/MONTAGE` pour Icecast (plusieurs serveurs possibles), ou ajoutez un encodeur de tout type dans **Configuration › Encodeurs**. La page du navigateur ne transmet pas le son.

Il n'y a qu'une sortie virtuelle : la pré-écoute s'entend donc à l'antenne. Pour la pré-écoute ou les voice tracks, utilisez RT Link depuis un autre ordinateur.

## Au quotidien

| Tâche | Commande |
| --- | --- |
| Redémarrer RT One | `systemctl restart rtone` |
| Lire les journaux | `journalctl -u 'rtone*' -n 100` |
| Changer la taille de l'écran ou le port | modifiez `/etc/rtone/env`, puis `systemctl restart rtone-display rtone rtone-web` |
| Mettre à jour RT One | relancez `00` et `01` avec la nouvelle version, par exemple `sudo RTONE_VERSION=1.1 ./01-install.sh`, puis `02` |

Si vous fermez la fenêtre de RT One, il redémarre après quelques secondes. Pour l'arrêter : `systemctl stop rtone`.

La base, les réglages et les enregistrements sont dans `/home/rtone/.local/share/rt-one`. Ajoutez ce dossier à vos sauvegardes.

## Sécurité

- N'ouvrez pas le port 6080 sur internet. Passez par un VPN comme WireGuard ou Tailscale.
- Le serveur VNC lui-même n'accepte que les connexions venant du serveur.
- Un serveur n'a pas de coffre système : RT One y garde les mots de passe des encodeurs et du FTP non chiffrés, dans son dossier de données. Limitez l'accès au serveur et à ses sauvegardes.
- Pour utiliser votre propre certificat, remplacez `/etc/rtone/web.crt` et `/etc/rtone/web.key`, puis lancez `systemctl restart rtone-web`.

## Dépannage

| Problème | Cause et solution |
| --- | --- |
| La connexion est refusée | Le compte `rtone` n'a pas encore de mot de passe : `passwd rtone` |
| Le processeur est très occupé | Vérifiez que `LP_NUM_THREADS=1` figure dans `/etc/rtone/env`, ou réduisez la taille de l'écran |
| « Fichier introuvable » dans le journal | La base de démonstration cite des titres absents de votre serveur. Ajoutez les vôtres |
| La musique d'un disque réseau n'apparaît pas | Montez-le sur le serveur, lisible par le compte `rtone`. Pour un conteneur non privilégié, montez-le sur l'hôte Proxmox, puis : `pct set 200 --mp0 /mnt/music,mp=/mnt/music,ro=1` |
