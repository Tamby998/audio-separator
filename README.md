# hira-masina

Decoupe une chanson en pistes separees (voix, instru, basse, batterie), en sort
les paroles synchronisees, et convertit une piste en MIDI pour la rejouer avec
un autre instrument. Tout tourne en local, sans internet et sans abonnement.

## Etat

- [x] Banc d'essai en ligne de commande (Demucs + Whisper + Basic Pitch)
- [x] Application de bureau en Rust : fenetre, depot de fichier, separation voix/playback
- [x] Paroles dans l'application (whisper-rs) : `paroles.txt` et `paroles.srt`
- [x] Separation plus propre : blocs qui se recouvrent, et une option *Qualite soignee*
- [ ] Export MIDI dans l'application
- [ ] Les 4 pistes separees (batterie, basse) dans l'application

## L'application de bureau

```bash
cargo run --release
```

Glissez une chanson dans la fenetre, cliquez sur *Separer les pistes*. Tout
arrive dans `~/Music/hira-masina/<nom de la chanson>/` :

| Fichier | Contenu |
|---|---|
| `playback.mp3` | la chanson sans la voix |
| `voix.mp3` | la voix seule |
| `paroles.txt` | les paroles, une ligne par phrase |
| `paroles.srt` | les memes paroles horodatees, pour les projeter |

Les paroles sont lues sur la voix isolee et non sur le melange : c'est ce qui change
tout quand la musique est forte. La langue est reconnue toute seule (francais,
malgache, anglais...). Decochez *Ecrire aussi les paroles* pour aller dix fois
plus vite quand seul le playback compte.

Les pistes sortent en MP3 256 kbps : 3,6 Mo par minute et demie de musique au
lieu de 20 Mo en WAV, pour une difference inaudible sur une sono. `--wav` donne
la version sans perte quand il faut retoucher dans GarageBand.

Les modeles sont telecharges au premier usage, puis gardes pour toujours dans
`~/Library/Application Support/hira-masina/modeles/` : 64 Mo pour la separation,
574 Mo pour les paroles, et 64 Mo de plus pour le second avis de la qualite
soignee, uniquement si vous cochez la case. Ensuite, plus besoin d'internet.

Egalement utilisable dans le terminal :

```bash
./target/release/hira-masina ma-chanson.mp3 [dossier-de-sortie] [--sans-paroles] [--wav] [--soigne]
```

### La qualite de la separation

Le reseau travaille par fenetres d'environ six secondes. Elles se recouvrent
d'un quart, avec un fondu croise : sans ce recouvrement, les bords de chaque
fenetre, qui sont les parties les plus faibles du resultat, se retrouvaient
colles bout a bout et la jointure s'entendait.

La case *Qualite soignee* ajoute deux choses de plus, pour environ quatre fois
le temps de calcul :

- chaque bloc passe deux fois dans le reseau, une fois tel quel et une fois
  tous signes inverses, et on garde la moyenne. Ce que le reseau separe
  vraiment change de signe avec l'entree ; le bruit qu'il invente, non ;
- un deuxieme modele, qui predit la voix au lieu du playback, donne un second
  avis, et on garde la moyenne des deux estimations.

Mesure sur 113 s de parole : la voix qui bave dans le playback passe de
-61,5 dB a -64,8 dB, et la rupture de pente aux jointures de x1,29 a x0,93.
Sur un fichier purement instrumental, ce qui bave dans la piste de voix passe
de -60,3 dB a -67,2 dB. Dans tous les cas la somme des deux pistes redonne
l'original a -93 dB, le plancher du 16 bits.

Ces deux fichiers d'essai sont synthetiques : ils ne disent rien de la qualite
sur du vrai chant. Seule une chanson de l'eglise peut le dire.

Rien de tout cela n'exige Python : la separation tourne par ONNX Runtime (modele
UVR-MDX-NET) et les paroles par whisper.cpp (modele large-v3-turbo quantifie),
les deux appeles depuis Rust. Les scripts ci-dessous restent le banc d'essai et
la reference de qualite.

## Installation

```bash
./scripts/installer.sh
```

Verifie : ffmpeg, puis deux environnements Python isoles
(`.venv` pour la separation et les paroles, `.venv-midi` pour le MIDI).

## Utilisation

Depose une chanson dans `entrees/`, puis :

```bash
# 1. Playback karaoke (voix + instru)
./scripts/separer.sh entrees/ma-chanson.mp3 --karaoke

# 1bis. Ou les 4 pistes separees
./scripts/separer.sh entrees/ma-chanson.mp3

# 2. Paroles en texte + sous-titres .srt
./scripts/paroles.sh sorties/htdemucs/ma-chanson/vocals.wav

# 3. Piste clavier/guitare en MIDI
./scripts/vers-midi.sh sorties/htdemucs/ma-chanson/other.wav
```

Variables utiles :

| Variable | Defaut | Pour quoi |
|---|---|---|
| `APPAREIL` | `cpu` | `mps` pour tenter le GPU Apple sur la separation |
| `MODELE` | `medium` | `large-v3` : paroles plus fideles, 3 a 4x plus lent |
| `LANGUE` | `French` | `Malagasy`, `English`... |

## Limite connue

Changer un instrument (clavier -> guitare) passe par le MIDI : la structure et
les notes sont conservees, mais le fichier demande une retouche a la main dans
GarageBand ou Reaper. Aucun outil local ne fait cette conversion proprement en
un clic.
