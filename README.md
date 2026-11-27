# hira-masina

Decoupe une chanson en pistes separees (voix, instru, basse, batterie), en sort
les paroles synchronisees, et convertit une piste en MIDI pour la rejouer avec
un autre instrument. Tout tourne en local, sans internet et sans abonnement.

## Etat

- [x] Banc d'essai en ligne de commande (Demucs + Whisper + Basic Pitch)
- [x] Application de bureau en Rust : fenetre, depot de fichier, separation voix/playback
- [ ] Paroles dans l'application (whisper-rs)
- [ ] Export MIDI dans l'application
- [ ] Les 4 pistes separees (batterie, basse) dans l'application

## L'application de bureau

```bash
cargo run --release
```

Glissez une chanson dans la fenetre, cliquez sur *Separer les pistes*. Au premier
lancement l'application telecharge son modele (64 Mo) et le garde pour toujours ;
ensuite elle n'a plus besoin d'internet. Les pistes arrivent dans
`~/Music/hira-masina/<nom de la chanson>/`.

Rien de tout cela n'exige Python : la separation tourne en Rust, par ONNX Runtime
(modele UVR-MDX-NET). Les scripts ci-dessous restent le banc d'essai et la
reference de qualite.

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
