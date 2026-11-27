# hira-masina

Decoupe une chanson en pistes separees (voix, instru, basse, batterie), en sort
les paroles synchronisees, et convertit une piste en MIDI pour la rejouer avec
un autre instrument. Tout tourne en local, sans internet et sans abonnement.

## Etat

- [x] Banc d'essai en ligne de commande (Demucs + Whisper + Basic Pitch)
- [x] Application de bureau en Rust : fenetre, depot de fichier, separation voix/playback
- [x] Paroles dans l'application (whisper-rs) : `paroles.txt` et `paroles.srt`
- [x] Separation plus propre : blocs qui se recouvrent, et une option *Qualite soignee*
- [x] Arranger le playback : repeter le refrain, tonalite, vitesse, fondus, medley
- [x] Reconnaissance des instruments et suggestions d'autres versions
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

## Arranger un playback

Onglet *Arranger*, ou glisser un fichier dessus. La forme d'onde s'affiche, on
ecoute, on glisse a la souris pour marquer une partie, et :

| Outil | Ce qu'il fait |
|---|---|
| Repeter x1 a x8 | la partie choisie revient autant de fois |
| Ne garder que ca | ne garde que la selection |
| Silence | de 0,5 a 10 s a la tete de lecture, pour parler entre deux parties |
| Tonalite | -6 a +6 demi-tons, sans toucher la vitesse |
| Vitesse | 0,7x a 1,3x, sans toucher la tonalite |
| Fondus | entree et sortie |
| Coller | un autre playback a la suite, pour un medley |

Les coupes s'accrochent par defaut aux debuts de mesure : une detection de tempo
(flux spectral, autocorrelation, recherche de phase) trouve la pulsation, sinon
une coupe au milieu d'une note fait un hoquet a chaque reprise. On peut basculer
sur *temps* ou *libre*.

*Annuler* remonte jusqu'a cinq retouches. *Enregistrer* ecrit
`<nom>-arrange-1.mp3` a cote de la source, qui n'est jamais ecrasee.

La tonalite et la vitesse passent par Signalsmith Stretch. Mesure : +2 demi-tons
sur un la 440 donnent 495,0 Hz au lieu de 493,88 attendus, soit 0,2 % (environ
4 centiemes de ton) ; a vitesse 0,80 la hauteur reste a 440,00 Hz exactement.

Scriptable aussi :

```bash
./target/release/hira-masina --arranger playback.mp3 --section 72 98 --fois 3
./target/release/hira-masina --arranger a.mp3 --coller b.mp3 --fondu-sortie 4
```

## Quels instruments jouent ?

```bash
./target/release/hira-masina --instruments playback.mp3
```

Ou le bouton *Quel instrument ? Que proposer ?*, dans l'onglet *Arranger* comme
sur une piste produite. Le modele est YAMNet (Google, AudioSet, 16 Mo,
Apache 2.0) : il note 521 sortes de sons toutes les 0,48 s. On ne garde que les
classes d'instruments, regroupees en familles, et on propose d'autres couleurs
pour le meme chant, dans les deux sens : une guitare appelle le piano ou le
saxophone, un piano appelle la guitare ou l'orgue. Une couleur deja presente
n'est jamais proposee.

Le score d'une famille est le **90e centile** de ses scores trame par trame, et
non leur moyenne. La moyenne ne marchait pas : sur un enregistrement solo un
instrument domine, mais dans un arrangement de groupe chaque instrument n'occupe
qu'une part du son a chaque instant, donc toutes les moyennes s'ecrasent sous le
seuil. Mesure sur un vrai karaoke malgache de 6 min 32 : la moyenne donnait 0,046
pour le piano (rien detecte), le centile donne 0,182.

| Enregistrement | Famille trouvee | Score |
|---|---|---|
| Satie, Gymnopedie n.3, piano | piano ou clavier | 0,67 |
| Guitare bossa-nova | guitare, puis basse | 0,50 / 0,10 |
| Jazz funk au saxophone | saxophone..., puis cuivres | 0,68 / 0,19 |
| Mendelssohn, sonate pour orgue | orgue | 0,74 |
| Karaoke malgache, groupe complet | piano ou clavier, puis guitare | 0,18 / 0,11 |
| Parole de synthese (temoin negatif) | aucun instrument | - |

Limite connue : sur un accord tenu de quelques secondes, sans vrai jeu, le modele
se trompe lourdement (un orgue d'eglise tenu 7 s est classe *alarme incendie*).
Il faut au moins une dizaine de secondes de musique jouee. Les dix sons les mieux
notes sont toujours affiches, pour pouvoir juger le resultat soi-meme.

Ce que cela ne fait PAS : rejouer la chanson sur un autre instrument. Cela
demande un export MIDI puis une retouche a la main (voir la limite plus bas).

## Une autre version du playback

Onglet *Arranger*, bloc « Une autre version de ce playback » : un clic, et la
version remplace le playback qu'on ecoute. *Annuler* revient en arriere.

| Version | Ce qu'elle fait |
|---|---|
| Acoustique | cymbales et charleston s'effacent, la caisse claire s'adoucit |
| Douce (adoration) | plus ronde, un demi-ton plus bas, entree en fondu |
| Pour l'assemblee | deux demi-tons plus bas, un peu plus lent |
| Entrainante | un ton plus haut, plus rapide, grave et aigu rehausses |
| Rythmee (ambiance) | batterie et grave en avant : entree, sortie, moment de fete |
| Pour repeter | nettement plus lente, sans changer la tonalite |
| Fond sonore | feutree, pour passer sous une priere |

```bash
./target/release/hira-masina --arranger playback.mp3 --version acoustique
```

La batterie est attenuee sans aucun modele : sur le spectrogramme, un son tenu
forme une ligne horizontale et un coup de batterie une ligne verticale. Un filtre
median le long du temps garde donc l'harmonique, un autre le long des frequences
garde le percussif (methode de Fitzgerald).

Mesure sur un karaoke malgache de 6 min 32, version Acoustique, en comparant les
attaques bande par bande :

| Bande | Acoustique | Rythmee |
|---|---|---|
| charleston, cymbales (6-13 kHz) | **-19,7 dB** | **+3,6 dB** |
| caisse claire, le claquant (2-5 kHz) | **-8,1 dB** | +1,0 dB |
| caisse claire, le corps (150-300 Hz) | -3,2 dB | +0,8 dB |
| grosse caisse (50-120 Hz) | +0,2 dB | +0,1 dB |
| temoin, piano et guitare (200 Hz-2 kHz) | -2,8 dB | -0,3 dB |

Donc : le haut du kit disparait ou ressort selon la version (23 dB d'ecart entre
les deux), la caisse claire suit, et **la grosse caisse ne bouge pas**. Une grosse caisse a une resonance tenue, que le filtre median prend pour
de l'harmonique. Pour l'enlever vraiment il faudrait une separation en 4 pistes
(Demucs), qui n'est pas dans l'application. Comptez environ 20 s de calcul pour
une chanson de 6 minutes.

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
