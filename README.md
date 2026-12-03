# x360wheel-ffb

Le volant Xbox 360 Wireless Racing Wheel de Microsoft (WRW01) a un vrai moteur de retour de force, mais sous Windows le pilote officiel ne s'en sert que pour vibrer. Ce programme le récupère : il parle directement au volant par le récepteur sans fil pour PC, présente aux jeux un volant virtuel, et renvoie au vrai volant les effets que le jeu demande.

Testé avec LibreCorsa et joy.cpl sur Windows 10. Pas encore essayé sur un gros jeu du commerce, les retours sont bienvenus.

## Ce qu'il faut

- Le volant **avec son bloc secteur**. Sur piles, il n'y a pas de retour de force.
- Le récepteur sans fil Xbox 360 pour Windows (USB `045E:0719`). Je n'ai pas essayé de clone.
- Windows 64 bits. Testé sous Windows 10 seulement.
- Pour compiler : Rust (`cargo`).

## Compiler et lancer

```
cargo build --release
target\release\x360wheel-ffb.exe
```

L'interface est en anglais ; le français se choisit dans Settings → Application.

## Première installation

Tout se fait depuis l'onglet Accueil, dans l'ordre affiché.

**1. Le récepteur.** Il doit passer du pilote Xbox de Windows au pilote WinUSB, sinon le programme ne peut pas lui parler. Le bouton « Installer le pilote WinUSB » utilise le WinUSB fourni avec Windows : rien n'est téléchargé et aucun certificat n'est ajouté. Si le programme n'arrive pas à ouvrir le récepteur juste après, débranchez-le et rebranchez-le. Zadig reste proposé en secours.

Tant que WinUSB est en place, les manettes Xbox 360 sans fil ne marchent plus normalement. Le bouton « Revenir au pilote Microsoft » remet tout comme avant.

**2. Le volant que voient les jeux.** Deux choix :

- **vJoy** : un volant générique, sans rien de spécial à faire. C'est le choix par défaut. vJoy 2.2.2 est livré avec le programme (pilote signé par Microsoft, fichiers d'origine dans `third_party/vjoy`) et s'installe en un clic, sans assistant. Le programme utilise les périphériques vJoy 11 à 14, un par volant, pour laisser vJoy 1 à 10 aux autres logiciels. Les jeux ne connaissent pas sa rotation : réglez-la dans le jeu.
- **Logitech G920 virtuel** : le volant se présente comme un G920, que beaucoup de jeux reconnaissent tout seuls, et annonce sa vraie rotation de 270°. C'est plus récent et moins testé. Il faut le pilote WinUHid, à compiler soi-même (`tools/build-winuhid.ps1`, Visual Studio et WDK), le mode test de Windows pour l'installer, et le programme doit tourner en administrateur. Les boutons pour activer ou désactiver le mode test sont dans l'application.

Le choix se fait par profil, donc on peut prendre vJoy pour un jeu et le G920 pour un autre.

**3. Le volant.** Appuyez sur le bouton Guide pour l'allumer, puis tournez-le un peu : il ne se signale que quand quelque chose bouge.

## Réglages

Les autres onglets :

- **Activité** : angle, pédales, boutons, force envoyée et effets demandés par le jeu, en direct.
- **Réglages** : force maximale et minimale, lissage, autocentrage, effets transmis et leur intensité, vibration en renfort de certains effets, rotation, courbe de direction, pédales, ordre des boutons. Tout s'applique sans redémarrer.
- **Tests des effets** : pour sentir chaque effet sans lancer de jeu.
- **Profils** : un jeu de réglages par jeu.
- **Journal** : connexions, erreurs, actions. Aussi dans `%LOCALAPPDATA%\x360wheel-ffb\journal.log`.

Les réglages sont dans `%APPDATA%\x360wheel-ffb\config.toml`.

Le volant tourne vraiment, gardez les mains dessus pendant les tests. Chaque effet a une durée limitée à environ 4,5 s et le programme le relance tant qu'il tourne : s'il plante, le volant s'arrête de lui-même. En quittant, la force est remise à zéro et l'autocentrage rétabli.

## Le protocole

Le point de départ, ce sont les notes du projet Linux [X360TrueWireless](https://github.com/NewAbbreviations950/X360TrueWireless/blob/main/docs/protocol.md). Je n'en ai pas repris de code, seulement le protocole qu'elles décrivent. Ce qui suit a été mesuré sur mon volant, et ne colle pas toujours à ces notes :

- Le voyant joueur (`00 00 08 46+slot`) est obligatoire : sans lui, le volant n'envoie presque rien. La demande de présence `08 00 0f c0` le fait se reconnecter et lui fait perdre son numéro, donc mieux vaut l'éviter et repérer le volant à son trafic.
- Rapports d'état `00 01 00 X0 .. 02 …` : l'octet 3 change pendant le retour de force (f0, 80, a0). Angle en octets 10-11 (signé), frein octet 8, accélérateur octet 9, boutons octets 6-7.
- Un effet lancé avec la durée `ff` dure environ 4,5 s. Pour le prolonger, il faut l'arrêter (`0b 04`) puis le relancer (`0b 08`) ; un simple relancement ne suffit pas.
- Autocentrage : `00 00 0b 10` le coupe, `00 00 0b 20` le remet. Gain global : `00 00 0b 7f`.
- Vibration : `00 01 0f c0 00 AA GG`, AA pour le moteur aigu, GG pour le grave.
- vJoy 2.2.2 transmet la force sur 16 bits signés sans étendre le signe : −2500 arrive en 63036. En DirectInput, une force constante négative tire à droite.

Le détail du G920 virtuel (descripteur, effets PID, HID++) est dans `docs/virtual-g920.md`.

## Le prototype Python

Le premier pont, en Python, est toujours là (`x360wheel_bridge.py`, avec `pip install -r requirements.txt`). Il ne gère que vJoy et se configure en ligne de commande (`--help`). Les scripts de `experiments/` sont ceux qui ont servi à trouver le protocole.

## Ce qui reste à faire

- Vérifier en jeu le sens et la force des effets de condition (ressort, amortisseur, friction, inertie).
- Confirmer l'ordre de quelques boutons du G920 virtuel (View/Menu, LS/RS) avec un jeu qui affiche son profil G920.
- Choisir le profil automatiquement selon le jeu lancé.

## Licence

Pas encore choisie. Une partie du code du G920 virtuel vient de SteeringWheelEmulator, sous licence non commerciale, et ça devra être pris en compte. vJoy, WinUHid et le code issu d'OpenFFBoard sont sous licence MIT. Le détail est dans `NOTICE.md`.
