# Code et données d'autres projets

Ce projet reprend du code ou des données des projets ci-dessous. Leurs licences s'appliquent
aux parties concernées ; celle de SteeringWheelEmulator interdit tout usage commercial, ce qui
s'étend au projet dans son ensemble tant que ces parties y figurent.

## Kit Logitech (Logitech Steering Wheel SDK) — binaire de Logitech, hors du dépôt

`LogitechSteeringWheel.dll` (version 8.81.15, 64 et 32 bits) est © Logitech Inc. et n'est pas
couvert par la licence de ce projet. Il n'est pas versionné : la release l'inclut tel quel,
signature Authenticode de Logitech intacte, pour que les jeux bâtis sur ce kit reconnaissent le
G920 virtuel sans logiciel Logitech. Voir `third_party/logisdk/README.md`.

## SteeringWheelEmulator — licence non commerciale

https://github.com/camborambo/SteeringWheelEmulator

Repris dans `src/g920.rs` : le descripteur HID authentique du Logitech G920 (relevé sur un vrai
volant), la disposition de son rapport d'entrée, et la logique de l'imitation HID++ 2.0
(fonctions Root, FeatureSet et retour de force `0x8123`), portée de C# vers Rust et adaptée.

```
Steering Wheel Emulator — Non-Commercial Source Available License

Copyright (c) 2026 Obert Kong

This is a hobby project. Source code in this repository is made available so
others can read, learn from, modify, and run it for personal, non-commercial
purposes.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to use,
copy, modify, merge, publish, and distribute the Software for personal,
non-commercial purposes only, subject to the following conditions:

1. The above copyright notice and this permission notice shall be included in
   all copies or substantial portions of the Software.

2. Non-commercial use only. The Software may not be used, sold, licensed,
   rented, or otherwise exploited for any commercial purpose, including but
   not limited to:
   - Selling the Software or derivatives for profit
   - Providing the Software as part of a paid product or service
   - Using the Software in a commercial or business setting where it supports
     revenue-generating activity

3. Contributions and forks for personal non-commercial use are welcome under
   the same terms.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

For commercial licensing, contact the copyright holder.
```

Non repris : la DLL du SDK Logitech Steering Wheel présente dans ce dépôt (© Logitech, hors
de sa licence).

## OpenFFBoard — licence MIT

https://github.com/Ultrawipf/OpenFFBoard

Repris dans `src/pid.rs` : les blocs PID (retour de force HID standard) du descripteur un axe.

```
MIT License

Copyright (c) 2020 Yannick Richter

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## WinUHid — licence MIT

https://github.com/cgutman/WinUHid — sous-module `third_party/WinUHid`, compilé par
`tools/build-winuhid.ps1` ; sa licence est dans `third_party/WinUHid/LICENSE`.

## vJoy 2.2.2 — licence MIT

https://github.com/BrunnerInnovation/vJoy — fichiers binaires non modifiés dans
`third_party/vjoy` (pilote signé par Microsoft, outils de configuration), installés par
l'application à la place de l'installateur officiel. Copyright (c) 2017 Shaul Eizikovich ;
licence dans `third_party/vjoy/LICENSE.txt`. Les DLL d'exécution Visual C++ du même dossier
sont les fichiers redistribuables de Microsoft.

## ViGEmBus — licence BSD 3-Clause

https://github.com/nefarius/ViGEmBus — paquet de pilote non modifié dans `third_party/vigembus`
(signé par Microsoft), installé par l'application pour la manette XInput facultative.
Copyright (c) 2016-2020, Nefarius Software Solutions e.U. ; licence dans
`third_party/vigembus/LICENSE.txt`. Client : crate `vigem-client` (CasualX, licence MIT).

## Protocole du volant

Les commandes du volant Xbox 360 proviennent des notes de rétro-ingénierie publiées par le
projet X360TrueWireless (https://github.com/NewAbbreviations950/X360TrueWireless), dépôt sans
licence : aucun code n'en est repris, seulement des faits sur le protocole.
