<img width="1906" height="615" alt="image" src="https://github.com/user-attachments/assets/623ac0ea-cc49-48a6-b82a-a9e0afc77666" />

# QuickNote

QuickNote est une application Windows pour réviser ses cours avec une IA. Les cours, les cartes,
les réglages et la recherche restent sur l'ordinateur. Ne sortent du PC que :

- ce qu'on envoie à une IA en ligne si on en a choisi une (Gemini, OpenAI…), y compris les images
  des pages scannées qu'on lui fait lire ;
- la vérification des mises à jour, auprès de GitHub ;
- le téléchargement de PP-StructureV3 (environ 2 Go, depuis python.org, PyPI et les serveurs de
  PaddlePaddle), seulement si on l'installe.

L'application est écrite en Rust, avec une interface dessinée par le processeur. Elle ne dépend ni
d'un navigateur, ni de Node, ni d'Electron.

## Ce qu'elle fait

- **Chat** sur ses cours : chaque réponse renvoie au passage du cours qui l'appuie, affiché à côté
  et surligné.
- **Documents** : texte, Markdown, Word, PowerPoint, Excel, OpenDocument et PDF. Les photos et les
  PDF scannés sont lus par l'OCR de Windows, ou par PP-StructureV3 (tableaux et formules), installé
  à la demande depuis Paramètres.
- **Quiz, flashcards et marathon**, créés à partir d'un cours. Les cartes reviennent au bon moment
  (algorithme FSRS).
- **Questions écrites** : la réponse, écrite avec ses mots, est comparée au cours par l'IA, point par
  point et passage à l'appui. L'élève garde le dernier mot.
- **Rappels de révision** et un écran d'accueil qui dit quoi revoir aujourd'hui.
- **Fournisseurs d'IA** : Gemini, OpenAI, OpenCode, NVIDIA NIM ou Ollama en local. Les clés sont
  chiffrées avec la protection de Windows.
- **Mises à jour signées** : l'application vérifie elle-même les nouvelles versions et n'installe
  que ce qui est signé par la clé du projet.

## Installer

Télécharge `QuickNote-Rust-Setup-x.y.z.exe` dans les
[Releases](https://github.com/slimanemekkaoui25/QuickNote/releases) et lance-le. L'installation se
fait pour l'utilisateur seul, sans droits d'administrateur.

L'installateur n'est pas signé par un certificat : Windows SmartScreen affiche un avertissement la
première fois. Les mises à jour suivantes passent par l'application et ne l'affichent pas.

Les données sont rangées dans `%APPDATA%\QuickNote Rust`. La désinstallation les garde.

## Développer

Il faut Windows 10 ou 11 x64 et Rust 1.89 ou plus récent. Pour lire les PDF, l'application a
besoin de `native/runtime/pdfium.dll`, qui n'est pas dans Git (voir « Construire l'installateur ») :
sans lui, deux tests de documents échouent.

```powershell
cd native
cargo run --release              # ouvre tes vraies données
cargo run --release -- --demo    # écran de démonstration, sans données
cargo test --release             # tous les tests
cargo clippy --release --all-targets
```

`--profil <dossier>` ouvre un autre dossier de données, pour essayer sur une copie.

Les tests n'appellent aucun service en ligne : les IA sont jouées par les tests sur cette machine.
Avec `CAPTURES=<dossier>`, les tests d'écran gardent une image de chaque étape.

## Construire l'installateur

Deux fichiers d'autres auteurs ne sont pas dans Git et doivent être posés à côté du code :

- `native/runtime/pdfium.dll` : le fichier `pypdfium2_raw/pdfium.dll` de pypdfium2 5.8.0
  (PDFium 149.0.7825), avec ses licences dans `native/runtime/licences/` ;
- NSIS 3 dans `native/installer/nsis/` (ou `makensis.exe` dans le PATH).

```powershell
powershell -ExecutionPolicy Bypass -File native\installer\construire.ps1
```

L'installateur sort dans `native\installer\sortie`. Avec `-Essai`, il s'installe sous un autre nom,
à côté de la vraie installation, pour tester sans risque.

## Publier une version

1. Monte le numéro dans `native/Cargo.toml` et sur les quatre lignes de `native/quicknote.rc`.
2. Lance `native\installer\publier.ps1`. Il construit l'installateur et signe la fiche de mise à
   jour avec la clé de `%USERPROFILE%\QuickNote-cle-signature`, créée une fois par
   `native\installer\cle.ps1`.
3. Ajoute les deux fichiers de `native\installer\sortie` à une Release GitHub marquée « Latest ».

La clé privée ne doit jamais entrer dans Git. Si elle est perdue, les applications déjà installées
ne peuvent plus se mettre à jour.

## Organisation

- `native/src` : l'application (écrans, stockage SQLite, IA, OCR, mises à jour).
- `native/tests` : les tests de parcours, qui ouvrent la fenêtre hors écran.
- `native/installer` : construction, signature et publication.
- `server/` : le script Python de PP-StructureV3 et la liste figée de ce qu'il installe.

Les éléments d'autres auteurs (icônes, photo du ciel) sont listés dans
[`native/LICENCES-TIERS.md`](native/LICENCES-TIERS.md). Les licences de PDFium accompagnent
`pdfium.dll` dans `native/runtime/licences/` et sont copiées dans l'installateur.
