# Retour de force du Xbox 360 Wireless Racing Wheel sous Windows

Sous Windows, le pilote officiel du volant Microsoft Xbox 360 Wireless Racing Wheel (WRW01)
ne fournit que la direction et les vibrations. Ce projet lui rend son retour de force : un
pont en espace utilisateur lit le volant par le récepteur sans fil, le recopie sur un
périphérique virtuel **vJoy**, et traduit pour le volant les effets que les jeux envoient à vJoy.

État au 3 décembre 2026 : entrées, force constante, autocentrage, lissage et vibration
fonctionnent, vérifiés dans LibreCorsa.

## Prérequis

1. **Pilote WinUSB sur le récepteur sans fil** (045e:0719), installé avec Zadig.
   Tant qu'il est en place, les manettes 360 sans fil ne passent plus par XInput.
   Retour arrière : désinstaller le périphérique dans le Gestionnaire de périphériques,
   en supprimant le pilote, puis rebrancher.
2. **vJoy 2.2.2.0** (fork BrunnerInnovation, signé). Dans *Configure vJoy*, périphérique 1 :
   axes X, Y, Z ; 16 boutons ; 1 POV en mode discret (« 4 Directions ») ;
   *Enable Effects* avec tous les effets.
3. **Python 3** et les paquets : `pip install -r requirements.txt`
4. Le **bloc secteur** du volant : sans lui, pas de retour de force.

## Application (Rust)

L'application `x360wheel-ffb` remplace le pont Python : même protocole, avec une interface.

```
cargo build --release
target\release\x360wheel-ffb.exe
```

Interface en anglais par défaut ; français dans Settings → Application.

Onglets :

| Onglet | Contenu |
|---|---|
| Accueil (Home) | installation pas à pas : récepteur et pilote WinUSB (Zadig téléchargé, vérifié et lancé ; retour au pilote Microsoft automatique), vJoy (installation et désinstallation de la version 2.2.2 officielle, vérification de version), configuration automatique de vJoy 1 (`vJoyConfig`), état du volant ; détail de toutes les vérifications |
| Activité | par volant : angle, pédales, boutons, force envoyée, vibration, autocentrage, courbe force / angle sur 10 s, effets demandés par le jeu |
| Réglages | force maximale et minimale, lissage, sens, autocentrage, effets transmis et leurs gains, vibration, rotation, courbe et zone morte de direction, mode et sens des pédales, ordre des boutons ; appliqués en direct |
| Tests des effets | force à gauche / à droite, choc, ressort, amortisseur, friction, inertie, vibration aiguë / grave, avec intensité et durée |
| Profils | un jeu de réglages par jeu : créer, renommer, supprimer, choisir ; démarrage automatique du pont |
| Journal | événements (connexions, commandes refusées, essais, erreurs) |

Configuration : `%APPDATA%\x360wheel-ffb\config.toml`.

Le pont Python et l'application ne peuvent pas tourner en même temps : un seul programme
à la fois peut ouvrir le récepteur et alimenter vJoy.

## Pont Python (prototype)

```
python x360wheel_bridge.py --max-force 80
```

| Option | Rôle | Défaut |
|---|---|---|
| `--max-force N` | force du volant pour 100 % demandés par le jeu (1 à 127) | 127 |
| `--slew N` | variation maximale de la force par seconde (0 = sans lissage) | 1000 |
| `--invert` | inverser le sens de la force | non |
| `--keep-autocenter` | garder l'autocentrage du volant quand un jeu a des effets | non |
| `--rotation D` / `--game-rotation D` | rotation du volant / supposée par le jeu, en degrés | 270 / 270 |
| `--periodic-rumble` | effets périodiques du jeu envoyés à la vibration | non |
| `--shock-rumble` | impulsion de vibration sur les chocs | non |
| `--rumble-gain P` | intensité de la vibration en % | 100 |
| `--rumble-split-hz F` | fréquence séparant moteur grave (dessous) et aigu (dessus) | 25 |
| `--ffb-log` | journal des paquets de retour de force reçus (`x360wheel_ffb.log`) | non |
| `--test` | essai de force : droite 6 s puis gauche 6 s, à 50 % | — |
| `--test-rumble` | essai de vibration : aigu, grave, choc | — |

Correspondance vJoy : X volant, Y accélérateur, Z frein, POV 1 croix directionnelle,
boutons dans l'ordre d'un Logitech G920 (1 A, 2 B, 3 X, 4 Y, 5 RB, 6 LB, 7 Start,
8 Back, 9 RS, 10 LS, 11 Guide). Le volant du slot N est recopié sur vJoy N+1.

Sécurité : le volant tourne réellement. L'effet est créé avec une durée limitée (environ 4,5 s)
et relancé toutes les 3 s : si le pont plante, le volant s'arrête seul. En quittant, le pont
remet la force à zéro, coupe la vibration et rétablit l'autocentrage.

## Fichiers

| Fichier | Rôle |
|---|---|
| `x360wheel_bridge.py` | le pont (point d'entrée) |
| `x360wheel_ffb.py` | traduction des effets vJoy en commandes pour le volant, vibration |
| `x360wheel_live.py` | lecture du récepteur ; seul, affiche les entrées en direct |
| `vjoy.py` | accès à vJoy par la DLL installée avec le pilote |
| `x360wheel_probe.py` | tout premier test de force (historique ; sa détection est dépassée) |
| `experiments/` | scripts des essais qui ont servi à établir le protocole |

## Protocole : ce qui a été mesuré sur le matériel

Point de départ : les notes de rétro-ingénierie du projet Linux
[X360TrueWireless](https://github.com/NewAbbreviations950/X360TrueWireless/blob/main/docs/protocol.md).
Ce dépôt n'affiche aucune licence : son code n'a pas été recopié, seul le protocole
documenté a servi. Mesures faites ici, parfois différentes de ces notes :

- **Voyant joueur obligatoire** : `00 00 08 46+slot`. Sans lui, le volant ne transmet presque
  rien. La demande de présence `08 00 0f c0` lui fait refaire sa liaison et efface son numéro
  de joueur : on le détecte plutôt à son trafic.
- **Rapports d'état** : `00 01 00 X0 .. 02 …`, l'octet 3 varie (f0 au repos, 80 et a0 pendant le
  retour de force), l'octet 5 vaut 02. Angle aux octets 10-11 (signé, −32768 gauche à +32767
  droite), frein octet 8, accélérateur octet 9 (0 à 255), boutons octets 6 et 7.
  Le volant n'envoie un rapport que quand quelque chose change.
- **Durée d'effet `ff`** : environ 4,5 s. Un démarrage `0b 08` pendant la lecture ne relance pas
  le compteur ; arrêt `0b 04` puis démarrage, oui.
- **Autocentrage** : `00 00 0b 10` le coupe, `00 00 0b 20` le rétablit (hors du canal `00 01 0f c0`).
  Gain global : `00 00 0b 7f`.
- **Vibration** : `00 01 0f c0 00 AA GG`, premier octet moteur aigu, second moteur grave.
- **vJoy 2.2.2** transmet la force (16 bits signés) dans un champ 32 bits sans conserver le
  signe : −2500 arrive en 63036.
- **Sens** : en DirectInput, une force constante négative tire à droite.

## À faire

- Vérifier sur le matériel le sens et l'intensité des effets de condition (ressort, amortisseur,
  friction, inertie), transmis par l'application mais pas encore éprouvés en jeu.
- Vibration XInput par une manette virtuelle (ViGEm).
- Choix automatique du profil selon le jeu lancé.
- Pilote HID dédié, pour se passer de vJoy.

## Licence

À décider.
