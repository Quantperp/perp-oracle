#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
docker build -t qp-verifier:rust .
if (( $# == 0 )); then set -- all; fi
QP_VERIFIER=docker cargo run --locked -- "$@"
