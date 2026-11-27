#!/usr/bin/env bash
# Installe tout ce dont le projet a besoin (a relancer sans risque).
set -euo pipefail

RACINE="$(cd "$(dirname "$0")/.." && pwd)"
cd "$RACINE"

command -v uv >/dev/null || { echo "uv manquant : brew install uv" >&2; exit 1; }

echo "1/3 ffmpeg"
command -v ffmpeg >/dev/null && echo "  deja installe" || brew install ffmpeg

echo "2/3 separation + paroles (Demucs, Whisper)"
uv venv --python 3.11 .venv
uv pip install --python .venv/bin/python demucs openai-whisper

echo "3/3 audio vers MIDI (Basic Pitch)"
uv venv --python 3.11 .venv-midi
uv pip install --python .venv-midi/bin/python "basic-pitch[onnx]" "setuptools<81"  # <81 : pkg_resources requis par resampy

echo
echo "Pret. Depose une chanson dans entrees/ puis :"
echo "  ./scripts/separer.sh entrees/ma-chanson.mp3 --karaoke"
