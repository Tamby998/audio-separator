#!/usr/bin/env bash
# Separe une chanson en pistes isolees avec Demucs.
#   ./scripts/separer.sh ma-chanson.mp3            -> voix / basse / batterie / autres
#   ./scripts/separer.sh ma-chanson.mp3 --karaoke  -> voix / playback (2 pistes)
set -euo pipefail

RACINE="$(cd "$(dirname "$0")/.." && pwd)"
PY="$RACINE/.venv/bin/python"
APPAREIL="${APPAREIL:-cpu}"   # mettre APPAREIL=mps pour tenter le GPU Apple

if [ $# -lt 1 ]; then
  echo "Usage: $0 <fichier audio> [--karaoke]" >&2
  exit 1
fi

FICHIER="$1"
[ -f "$FICHIER" ] || { echo "Fichier introuvable : $FICHIER" >&2; exit 1; }
[ -x "$PY" ] || { echo "Environnement absent. Lance : ./scripts/installer.sh" >&2; exit 1; }

OPTIONS=(-o "$RACINE/sorties" -n htdemucs -d "$APPAREIL")
if [ "${2:-}" = "--karaoke" ]; then
  OPTIONS+=(--two-stems=vocals)
  echo "Mode karaoke : voix + playback"
else
  echo "Mode complet : voix + basse + batterie + autres"
fi

echo "Separation de \"$(basename "$FICHIER")\"... (1 a 3 min)"
"$PY" -m demucs "${OPTIONS[@]}" "$FICHIER"

NOM="$(basename "${FICHIER%.*}")"
echo
echo "Termine. Pistes dans :"
echo "  $RACINE/sorties/htdemucs/$NOM/"
ls -1 "$RACINE/sorties/htdemucs/$NOM/" 2>/dev/null || true
