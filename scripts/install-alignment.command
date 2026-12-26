#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
echo 'Spotyrust Lyrics Engine 3.2 • Apple Silicon'
echo 'Installs a private Python environment, Hybrid Demucs and MMS_FA for local processing.'
echo 'MMS_FA by Pratap et al. is for non-commercial use under CC BY-NC 4.0.'
echo 'https://docs.pytorch.org/audio/2.8/generated/torchaudio.pipelines.MMS_FA.html'
echo 'Several GB of free space and an internet connection are required.'
if [[ "$(uname -m)" != arm64 ]]; then echo "Run on Apple Silicon without Rosetta."; exit 1; fi
if [[ -z "${CI:-}" ]]; then
    read -r -p "Install models for non-commercial use? [y/N] " answer
    [[ "$answer" == y || "$answer" == Y ]] || exit 0
fi
root="$HOME/.spotyrust-align-3.2"
mkdir -p "$root"
rm -f "$root/ready"
python3 -m venv "$root/bootstrap"
"$root/bootstrap/bin/python" -m pip install 'uv==0.8.15'
uv="$root/bootstrap/bin/uv"
"$uv" venv --python 3.11 --allow-existing "$root/engine"
python="$root/engine/bin/python"
"$uv" pip install --python "$python" 'torch==2.8.0' 'torchaudio==2.8.0' 'soundfile==0.13.1' 'numpy==2.2.6' 'uroman==1.3.1.1'
export TORCH_HOME="$root/weights"
"$python" -I "spotyrust.app/Contents/Resources/align.py" --setup
touch "$root/ready"
echo 'Ready. Restart spotyrust and open lyrics. To disable, remove ~/.spotyrust-align-3.2/ready.'
