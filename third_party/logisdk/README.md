# Kit Logitech (Logitech Steering Wheel SDK) — hors du dépôt

`LogitechSteeringWheel.dll` est © Logitech Inc. et n'est pas couvert par la licence de ce
projet. Les fichiers ne sont **pas** versionnés (voir `.gitignore`) : ils sont seulement copiés
dans la release par `tools/package.ps1`, s'ils sont présents ici.

| Fichier | Rôle |
|---|---|
| `x64\LogitechSteeringWheel.dll` | kit pour les jeux 64 bits |
| `x86\LogitechSteeringWheel.dll` | kit pour les jeux 32 bits |

Version 8.81.15, runtime d'origine de Logitech Gaming Software, non modifié (signature
Authenticode « Logitech Inc » valide). SHA-256 :

- x64 : `ACDA0C6D7AA18DFD566B569F7ACD7114297D999EC165DC390720A06027719336`
- x86 : `95D747F65489CA643AA40BFD5309C4038F4BD613A542F89202614B6A499BB592`

À quoi il sert : les jeux bâtis sur ce kit (NFS Heat…) le chargent d'après
`HKLM\SOFTWARE\Classes\CLSID\{63BD165D-1584-4E75-AB56-08330350545F}\ServerBinary`. Sans lui, ils
ne reconnaissent aucun volant Logitech. La version de G HUB ne voit que les volants gérés par
G HUB ; celle-ci passe par DirectInput et voit le G920 virtuel. L'application la copie dans
`%ProgramData%\x360wheel-ffb\logisdk\` et la déclare le temps d'une session G920
(`src/oemreg.rs`), puis restaure l'ancienne déclaration.
