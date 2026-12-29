#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

compiler=${LEAN_SVM_DIR:-.lean-svm}
revision=8393f43f591e5caf7a0b4e68725d0d231bc7bc44
if [[ $(git -C "$compiler" rev-parse HEAD) != "$revision" ]]; then
  echo "Set LEAN_SVM_DIR to a lean-svm checkout at $revision" >&2
  exit 1
fi
svm="$(cd "$compiler" && pwd)/.lake/build"
if [[ ! -x "$svm/bin/lean-svm" ]]; then
  echo "Build lean-svm first (see README.md)" >&2
  exit 1
fi
mkdir -p build
export LEAN_PATH="$PWD/build:$svm/lib/lean"
lean -o build/Feed.olean Feed.lean
lean FeedProperties.lean
"$svm/bin/lean-svm" build Feed Quantperp.Feed.publish -o build/feed.so --require-read-bounds
lean -o build/Publisher.olean Publisher.lean
"$svm/bin/lean-svm" build Publisher Quantperp.Publisher.write -o build/publisher.so --require-read-bounds
shasum -a 256 -c feed.sha256
