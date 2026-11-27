#!/usr/bin/env bash
# Transcrit les paroles d'un fichier audio (texte + sous-titres synchronises).
#   ./scripts/paroles.sh sorties/htdemucs/ma-chanson/vocals.wav
#   LANGUE=Malagasy MODELE=large-v3 ./scripts/paroles.sh vocals.wav
# Astuce : transcris la piste vocals.wav (pas le mix), le resultat est bien meilleur.
set -euo pipefail

RACINE="$(cd "$(dirname "$0")/.." && pwd)"
PY="$RACINE/.venv/bin/python"
MODELE="${MODELE:-medium}"      # medium = rapide ; large-v3 = meilleur mais 3 a 4x plus lent
LANGUE="${LANGUE:-French}"

if [ $# -lt 1 ]; then
  echo "Usage: $0 <fichier audio>" >&2
  exit 1
fi

FICHIER="$1"
[ -f "$FICHIER" ] || { echo "Fichier introuvable : $FICHIER" >&2; exit 1; }
[ -x "$PY" ] || { echo "Environnement absent. Lance : ./scripts/installer.sh" >&2; exit 1; }

DEST="$RACINE/sorties/paroles"
mkdir -p "$DEST"

echo "Transcription ($MODELE, $LANGUE)... premiere fois : telechargement du modele."
"$PY" -m whisper "$FICHIER" \
  --model "$MODELE" \
  --language "$LANGUE" \
  --output_dir "$DEST" \
  --output_format all \
  --fp16 False

echo
echo "Termine. Fichiers .txt / .srt / .vtt dans :"
echo "  $DEST/"
