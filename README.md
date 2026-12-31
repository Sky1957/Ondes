# Ondes

![Logo d’Ondes](assets/Ondes-128.png)

Ondes joue le son de votre téléphone sur votre PC, en Bluetooth, et pilote sa musique. Il marche avec un iPhone ou un Android, sous Windows et sous Linux, sans rien installer sur le téléphone.

![Le panneau d’Ondes en thème sombre et en thème clair, avec un morceau en cours, trois téléphones et le volume](docs/apercu.png)

- **Discret** : une icône dans la barre des tâches, un panneau qui s’ouvre d’un clic.
- **Automatique** : le téléphone se connecte tout seul, et se reconnecte après une coupure.
- **Complet** : titre, pochette, commandes, volume, batterie, appels et Siri, selon le téléphone et le système.
- **Sur Stream Deck** : un addon met la musique et les appels sur les touches.
- **En français**.

## Sommaire

- [Ce qui marche avec votre téléphone](#ce-qui-marche-avec-votre-téléphone)
- [Installation](#installation)
- [Utilisation](#utilisation)
- [Addon Stream Deck](#addon-stream-deck)
- [Statut Discord](#statut-discord)
- [Réglages et journal](#réglages-et-journal)
- [Sécurité et vie privée](#sécurité-et-vie-privée)
- [Dépannage](#dépannage)
- [Compiler](#compiler)
- [Organisation des fichiers](#organisation-des-fichiers)
- [Licence](#licence)

## Ce qui marche avec votre téléphone

| | iPhone, Windows | Android, Windows | iPhone ou Android, Linux |
| --- | --- | --- | --- |
| Son du téléphone sur le PC | Oui | Oui | Oui |
| Lecture, pause, piste suivante et précédente | Oui | Oui | Oui |
| Titre, artiste et pochette | Oui | Non | Oui |
| Volume | Celui du téléphone | Celui du son reçu | Celui du téléphone |
| Batterie | Oui | Non | Oui |
| Aléatoire et répéter | Oui | Non | Oui, si l’app le permet |
| J’aime, avancer et reculer | Oui | Non | Non |
| Appels et Siri | Oui | Non | Non |
| Addon Stream Deck | Oui | Oui | Non |

Avec un Android, Windows ne transmet ni le titre, ni la pochette, ni la batterie : c’est une limite de Windows.

**État des essais.** L’iPhone sous Windows est la configuration la plus éprouvée. Android sous Windows et la version Linux sont nouveaux : ils ont été vérifiés par des tests et avec des téléphones simulés, pas encore avec de vrais appareils. Vos retours dans les [issues](https://github.com/Sky1957/Ondes/issues/new/choose) aident beaucoup.

## Installation

Téléchargez la dernière version dans les [Releases](https://github.com/Sky1957/Ondes/releases) de ce dépôt.

| Fichier | Pour |
| --- | --- |
| `Ondes.exe` | Windows 10 (version 2004) ou plus récent |
| `ondes-linux-x86_64.tar.gz` | Linux sur PC |
| `ondes-linux-aarch64.tar.gz` | Linux sur ARM 64 bits |
| `Ondes.streamDeckPlugin` | Addon Stream Deck, sous Windows |

### Windows

1. Appairez le téléphone dans `Paramètres > Bluetooth et appareils`.
2. Lancez `Ondes.exe`. Il n’y a rien à installer : gardez-le dans un dossier de votre choix.
3. Cliquez sur l’icône d’Ondes dans la barre des tâches, puis sur la tuile du téléphone.

L’exécutable n’est pas signé : Windows SmartScreen peut afficher un avertissement au premier lancement.

### Linux

```bash
tar xzf ondes-linux-x86_64.tar.gz
cd ondes-linux-x86_64
./installer.sh
```

L’installation se fait dans votre dossier personnel, sans root. `./installer.sh --retirer` désinstalle. Appairez ensuite le téléphone dans les réglages Bluetooth du bureau et ouvrez Ondes.

Le même fichier convient à toutes les distributions avec glibc 2.28 ou plus récent (Debian 10, Ubuntu 20.04, Fedora 29, RHEL 8, Arch, openSUSE…), en X11 comme en Wayland. Alpine et postmarketOS, qui utilisent musl, ne sont pas pris en charge ; NixOS demande `nix-ld`.

Il faut aussi BlueZ, et un son capable de recevoir du Bluetooth :

| Distribution | Paquet |
| --- | --- |
| Debian, Ubuntu, Mint | `libspa-0.2-bluetooth` avec PipeWire, ou `pulseaudio-module-bluetooth` avec PulseAudio |
| Arch | `pipewire-audio` |
| Fedora | Déjà présent |

Sous GNOME, l’extension « AppIndicator » est nécessaire pour voir l’icône dans la barre. Sans elle, relancer Ondes affiche sa fenêtre.

## Utilisation

- **Clic sur l’icône** : ouvre ou ferme le panneau. Sous Windows, il se ferme aussi avec un clic ailleurs ou `Échap`.
- **Moitié gauche d’une tuile** : connecte ou déconnecte le téléphone.
- **Moitié droite d’une tuile** : active la connexion automatique, au démarrage et après une coupure.
- **Clic droit sur l’icône** : menu rapide, avec le lancement au démarrage et les pochettes en ligne.
- **À propos** (bouton « i » du panneau, ou clic droit) : version, auteur, licence, page GitHub et signalement d’un bug.

Le panneau suit le thème clair ou sombre du système et sa couleur d’accent. La carte du morceau prend les couleurs de la pochette.

### Piloter un Android sous Windows

Si Ondes le demande, ouvrez une fois les réglages Bluetooth du téléphone et touchez le nom du PC. Le PC devient alors une petite télécommande Bluetooth pour le téléphone.

## Addon Stream Deck

![Quinze touches de l’addon Ondes pour Stream Deck](docs/streamdeck.png)

Double-cliquez `Ondes.streamDeckPlugin` pour l’installer. Il faut Stream Deck 6.5 ou plus récent. Les touches sont dans la catégorie « Ondes ».

- **Téléphone** : connecter ou déconnecter, connexion automatique, batterie, ouvrir le panneau.
- **Musique** : lecture ou pause, pistes, pochette, aléatoire, répéter, j’aime, avancer et reculer.
- **Volume** : plus, moins et couper le son. Empilées, les trois touches forment un curseur vertical.
- **Barre de progression** : placez côte à côte Reculer, Lecture et Avancer.
- **Appels** : quand l’iPhone sonne, une page dédiée s’affiche avec le nom de la personne, puis se referme.
- **Siri** : maintenez la touche et parlez.

Si Ondes est fermé, un appui le lance puis exécute l’action.

## Statut Discord

Ondes peut afficher le morceau en cours dans votre profil Discord, avec sa pochette et un bouton pour l’écouter.

1. Créez une application dans le [portail développeurs de Discord](https://discord.com/developers/applications) et copiez son identifiant.
2. Quittez Ondes, puis mettez cet identifiant dans `DiscordClientId`, dans le [fichier de réglages](#réglages-et-journal).
3. Dans Discord, activez le partage de l’activité détectée, puis relancez Ondes.

Le menu de l’icône permet ensuite de couper ou de remettre ce statut.

## Réglages et journal

| Système | Dossier |
| --- | --- |
| Windows | `%AppData%\APBCPlus` |
| Linux | `~/.config/ondes` |

Les réglages sont dans `settings.json`, le journal dans `ondes.log`. Quittez Ondes avant de modifier les réglages à la main. Relisez le journal avant de le partager : il contient le nom de vos téléphones.

## Sécurité et vie privée

- **Aucun compte, aucune statistique.** Vos réglages restent sur le PC.
- **Pochettes** : l’artiste, le titre et l’album du morceau sont envoyés à Apple, Deezer ou MusicBrainz pour trouver l’image. Cela se coupe dans le menu : `Pochettes en ligne`.
- **Discord** : rien n’est envoyé tant que le statut n’est pas configuré.
- **Télécommandes** : l’addon parle à Ondes par un canal local, réservé à votre compte sur le PC. Les commandes sont limitées à une liste connue.
- **Bluetooth** : les touches ne sont envoyées qu’au téléphone appairé, sur une liaison chiffrée.

Un programme malveillant qui tourne déjà sous votre compte pourrait piloter Ondes comme vous. Pour signaler une faille, voir [`SECURITY.md`](SECURITY.md).

## Dépannage

| Problème | Solution |
| --- | --- |
| Le téléphone n’apparaît pas | Appairez-le d’abord dans les réglages Bluetooth du système. |
| Connecté, mais aucun son | Vérifiez le volume du téléphone et la sortie audio choisie sur le téléphone. |
| Le son arrive, mais pas les commandes (Android, Windows) | Dans les réglages Bluetooth du téléphone, touchez le nom du PC. |
| « Refusé par le téléphone » | Supprimez l’association sur le PC et sur le téléphone, puis appairez-les de nouveau. |
| Linux : « ce PC ne sait pas recevoir de son Bluetooth » | Installez le paquet de votre distribution indiqué dans [Linux](#linux), puis rouvrez la session. |
| Linux : pas d’icône dans la barre | Installez l’extension AppIndicator sous GNOME, ou relancez Ondes pour afficher sa fenêtre. |
| Linux : fenêtre noire ou absente | Lancez `ONDES_SANS_OPENGL=1 ~/.local/bin/ondes`. |

## Compiler

Il faut [Rust](https://rustup.rs). Sous Windows, il faut aussi les outils de compilation C++ de Visual Studio.

```bash
cd rust
cargo build --release
```

Windows produit `Ondes.exe` et `ondes-streamdeck.exe` dans `rust/target/release`. Copiez le second dans `streamdeck/com.sky.apbcplus.sdPlugin/bin/Ondes.StreamDeck.exe`.

Pour Linux, [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) donne un fichier qui marche aussi sur les anciennes distributions, même compilé depuis Windows :

```bash
cargo zigbuild --release -p ondes --target x86_64-unknown-linux-gnu.2.28
cargo zigbuild --release -p ondes --target aarch64-unknown-linux-gnu.2.28
```

`cargo test` lance les tests.

## Organisation des fichiers

| Emplacement | Contenu |
| --- | --- |
| `rust/ondes/` | L’application. Ce qui est propre à Linux est dans `src/linux/`, l’interface dans `ui/app.slint`. |
| `rust/streamdeck/` | Le programme de l’addon Stream Deck |
| `streamdeck/` | Les images, la page de réglages et la description de l’addon |
| `linux/` | L’installateur et la notice de la version Linux |
| `assets/` | L’icône d’Ondes et les pictogrammes dessinés pour Linux |
| `docs/` | Les images de ce fichier |
| `LICENSE`, `NOTICE`, `LICENCES-TIERCES.txt` | La licence d’Ondes et celles des bibliothèques utilisées |

## Licence

Ondes, créé par [Sky1957](https://github.com/Sky1957/Ondes). Copyright 2026 Sky1957.

Le code source est disponible sous licence Apache 2.0, avec la [Commons Clause](https://commonsclause.com/) et une condition sur la mention de l’auteur. Ce n’est pas une licence « open source », car la vente est interdite.

| Vous pouvez | Vous ne pouvez pas |
| --- | --- |
| Utiliser Ondes gratuitement, aussi dans une entreprise | Vendre Ondes, modifié ou non |
| Modifier Ondes pour vos besoins | Vendre un service dont la valeur vient surtout d’Ondes |
| Partager gratuitement votre version, avec les fichiers `LICENSE` et `NOTICE` | Retirer ou cacher la mention de l’auteur |

Ce résumé ne remplace pas le texte complet, dans [`LICENSE`](LICENSE).

L’idée vient d’[AudioPlaybackConnector](https://github.com/ysc3839/AudioPlaybackConnector), de Richard Yu (licence MIT). Ondes n’est lié ni à Apple, ni à Google, ni à Elgato, ni à Discord.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

## Contact

Pour un bug ou une idée, ouvrez une [issue](https://github.com/Sky1957/Ondes/issues/new/choose). Pour une faille de sécurité, utilisez le [signalement privé](https://github.com/Sky1957/Ondes/security/advisories/new).
