#!/usr/bin/env bash
# Convertit une piste audio en MIDI (pour rejouer le clavier en guitare, etc.).
#   ./scripts/vers-midi.sh sorties/htdemucs/ma-chanson/other.wav
# Le MIDI obtenu garde la structure et les notes ; ouvre-le dans GarageBand ou
# Reaper et choisis l'instrument voulu. Prevois une retouche manuelle.
set -euo pipefail

RACINE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$RACINE/.venv-midi/bin/basic-pitch"

if [ $# -lt 1 ]; then
  echo "Usage: $0 <fichier audio>" >&2
  exit 1
fi

FICHIER="$1"
[ -f "$FICHIER" ] || { echo "Fichier introuvable : $FICHIER" >&2; exit 1; }
[ -x "$BIN" ] || { echo "Environnement MIDI absent. Lance : ./scripts/installer.sh" >&2; exit 1; }

DEST="$RACINE/sorties/midi"
mkdir -p "$DEST"

echo "Conversion en MIDI de \"$(basename "$FICHIER")\"..."
"$BIN" "$DEST" "$FICHIER" --save-midi --sonify-midi

echo
echo "Termine. MIDI dans :"
echo "  $DEST/"
echo "Le fichier *_basic_pitch.mid s'ouvre directement dans GarageBand."
