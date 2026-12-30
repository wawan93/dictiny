#!/bin/bash
# Downloads the TinyASR models into models/ (46 MB unpacked). Files that are already there and intact are kept.
set -euo pipefail
cd "$(dirname "$0")/.."

revision=0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239
base="https://huggingface.co/TelegramMessenger/TinyASR/resolve/$revision/models"

fetch() {
	local name=$1 sha256=$2
	if ! shasum -a 256 --check --status <<<"$sha256  models/$name" 2>/dev/null; then
		echo "$name"
		curl --fail --location --silent --show-error "$base/$name.gz" | gunzip >"models/$name.part"
		shasum -a 256 --check --status <<<"$sha256  models/$name.part" || { echo "$name: wrong checksum" >&2; return 1; }
		mv "models/$name.part" "models/$name"
	fi
}

mkdir -p models
fetch en-ru-uk.tzf 78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69
fetch silero_vad.onnx f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31
fetch tinylid.bin fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc
fetch tinypar.tpar 0a1d94dd4580a67ba3a38946ff66681e2640bf02e411604410a12b6103896ac9
