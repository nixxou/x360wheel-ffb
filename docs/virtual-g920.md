# G920 virtuel : plan

But : proposer, à côté de vJoy, un **périphérique virtuel qui se présente comme un Logitech
G920** (`046D:C262`), pour que les jeux récents reconnaissent un volant connu, et lui faire
**annoncer une rotation de 270°** aux jeux qui la demandent.

L'utilisateur choisit dans les réglages : **vJoy** ou **G920 virtuel**. Le côté récepteur
(WinUSB, voyant, lecture du volant, commandes de force et de vibration) ne change pas.

```
récepteur → application → [ vJoy | G920 virtuel (WinUHid) ] → jeu
jeu → effets → [ DLL vJoy | WinUHid ] → application → volant
```

## Briques

| Brique | Rôle | Licence | Remarque |
|---|---|---|---|
| [WinUHid](https://github.com/cgutman/WinUHid) | pilote UMDF de périphérique HID virtuel ; API : créer un périphérique (VID, PID, descripteur), envoyer des rapports d'entrée, recevoir écritures et lectures (rapports de sortie, « features ») | MIT | pas de binaire publié : à compiler (Visual Studio + WDK) ; pilote signé en mode test : le mode test n'est nécessaire que pendant l'installation |
| SteeringWheelEmulator | même idée (G920 / Fanatec virtuels) | non commerciale | lecture seule, aucune reprise de code |

## Retour de force : deux voies

**Voie A (à essayer d'abord) : G920 + retour de force HID standard (PID).**
Le descripteur du périphérique virtuel déclare les commandes d'un G920 **et** une collection
PID (Physical Interface Device). Sans logiciel Logitech installé, DirectInput passe alors par
le pilote PID de Windows, qui envoie les effets sous forme de rapports HID au périphérique ;
WinUHid nous les remet. C'est ce que fait vJoy en interne : on réutilise toute la traduction
actuelle (`ffb.rs`), il faut seulement décoder les rapports PID nous-mêmes et répondre aux
« features » (création d'effet, état de la mémoire d'effets).

- Avantages : pas de DLL COM à écrire ; mêmes effets que vJoy ; code 100 % Rust côté application.
- Risques : un jeu qui pilote le G920 par le SDK Logitech (G HUB) ne passera pas par là ;
  G HUB installé pourrait s'attacher au périphérique virtuel (contournement connu : révision
  matérielle différente dans l'identifiant).

**Voie B (si A ne suffit pas) : descripteur exact du G920 + pilote d'effets DirectInput OEM.**
DLL COM (`IDirectInputEffectDriver`) enregistrée pour `VID_046D&PID_C262`, qui reçoit les effets
du jeu et les transmet à l'application. C'est la voie de SteeringWheelEmulator. Plus lourd
(C++ ou Rust COM, enregistrement registre, sessions).

## Choix retenu (3 décembre 2026, soir) : descripteur authentique + pilote d'effets OEM + HID++

À la demande de l'utilisateur (pas de volant « bâtard » qui mélange les deux), le mode G920
suit maintenant la voie B, comme SteeringWheelEmulator :

- descripteur **exact** d'un G920, sans blocs PID (`src/pid.rs` supprimé) ;
- retour de force DirectInput par **notre DLL** `x360wheel_ffb_oem.dll` (crate `oem/`,
  64 et 32 bits), inscrite pour `VID_046D&PID_C262` le temps de la session par
  `src/oemreg.rs` (sauvegarde puis restauration du registre, réparation après plantage) ;
- la DLL ne calcule rien : elle tient la liste des effets pour répondre au jeu et pousse chaque
  appel dans une file en mémoire partagée ; l'application (`src/oem.rs`) les traduit en
  paquets `Ffb`, puis la traduction habituelle vers le volant (conditions jouées par le volant) ;
- kit Logitech (`LogitechSteeringWheel.dll`) : non livré ; s'il est fourni par l'utilisateur
  (`%ProgramData%\x360wheel-ffb\logisdk\x64` et `x86`, ou installation Logitech Gaming Software),
  il est déclaré pour la session.

## Choix précédent (3 décembre 2026) : descripteur authentique + PID + HID++

Sur accord de l'utilisateur pour adopter la licence non commerciale de SteeringWheelEmulator
(voir `NOTICE.md`), `src/g920.rs` reprend leur descripteur HID authentique du G920 (relevé sur
un vrai volant : 19 boutons, croix, X 16 bits, pédales 8 bits inversées Y/Z/Rz, deux
collections HID++ 0xFF43 en rapports 0x11/0x12) et la logique de leur imitation HID++ 2.0
(Root, FeatureSet, retour de force 0x8123), portée en Rust.

- Les blocs PID de `src/pid.rs` sont insérés dans la collection joystick : sans pilote
  Logitech installé, Windows les utilise pour les jeux DirectInput (voie A).
- Les « features » PID passent en 0x21-0x23 pour ne pas entrer en conflit avec les rapports
  HID++ 0x11/0x12.
- Les requêtes HID++ reçoivent leur réponse en rapport d'entrée ; leurs effets sont traduits
  en paquets `Ffb` (index 101-107) pour la même traduction vers le volant.
- La plage de rotation HID++ (aperture) annonce toujours celle du vrai volant (270° par
  défaut) : une demande de 900° est ignorée et le jeu relit 270°.

## Rotation annoncée

Les jeux qui utilisent le SDK Logitech lisent et règlent la plage de rotation
(`LogiGetOperatingRange` / `LogiSetOperatingRange`). Objectif : répondre 270° et ignorer les
demandes de changement. Chemin exact (HID++ vers le volant ou service Logitech) à établir ;
sans réponse, le rapport variable de l'application reste la solution.

## Étapes

1. **Choix du périphérique dans le code** : interface commune « périphérique de jeu » (état des
   commandes, réception des effets) ; vJoy en est la première implémentation. Réglage
   `virtual_device` (vJoy par défaut).
2. **WinUHid** : compiler le pilote et la DLL — **fait** : sous-module `third_party/WinUHid`
   (commit `d6cebbe`), script `tools/build-winuhid.ps1`, fichiers dans `build/winuhid/`
   (`WinUHidDriver.dll`, `.inf`, `.cat` signé par le certificat de test du WDK, `WinUHid.dll`).
   Installation : **faite et vérifiée** le 3 décembre 2026 avec `tools/install-winuhid.ps1`
   (certificat de test du WDK ajouté aux magasins Root et TrustedPublisher de la machine,
   périphérique racine `Root\WinUHid` créé par SetupAPI, pilote installé, état OK, sans
   redémarrage). `experiments/winuhid_smoke_test.py` crée une manette virtuelle de test :
   Windows la voit comme « HID-compliant game controller ». Désinstallation :
   `tools/uninstall-winuhid.ps1`. Reste à intégrer ces scripts à la page d'accueil.

   **Droits administrateur obligatoires** : l'INF de WinUHid réserve l'accès au pilote aux
   administrateurs (`D:P(A;;GA;;;BA)(A;;GA;;;SY)(A;;GA;;;UD)`), ce qui est voulu (un programme
   capable de créer des périphériques HID pourrait simuler clavier et souris). En mode G920
   virtuel, l'application doit donc être lancée en administrateur (relance proposée par
   l'application).
3. **Descripteur** : commandes d'un G920 (direction 16 bits, pédales, boutons, croix) + collection
   PID calquée sur celle de vJoy (types d'effets : constante, rampe, périodiques, conditions).
4. **Décodage PID** dans l'application : rapports de sortie et « features » → les mêmes paquets
   `Ffb` qu'aujourd'hui avec vJoy.
5. **Essais** : un jeu DirectInput simple, puis un jeu qui connaît le G920 ; vérifier la
   reconnaissance, le sens, les conditions.
6. **Rotation annoncée** (SDK Logitech), puis voie B si nécessaire.

## Points ouverts

- Pas de binaire WinUHid publié : compilation nécessaire (WDK) ou distribution de notre propre build signé en mode test.
- Mode test et Secure Boot pendant l'installation : à bien expliquer dans l'application.
- Comportement exact des jeux qui connaissent le G920 face à un G920 qui déclare un retour de force PID.
