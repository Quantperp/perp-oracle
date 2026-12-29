#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
out="$PWD/build"
mkdir -p "$out"
src=${PERCOLATOR_DIR:-.percolator}
(
  cd "$src"
  lake build lean-svm:lean-svm Percolator.Core.Program Percolator.OracleAdapter Percolator.PropAmm Percolator.LimitBook
  export LEAN_PATH=".lake/packages/lean-svm/.lake/build/lib/lean:.lake/build/lib/lean"
  compile() {
    .lake/packages/lean-svm/.lake/build/bin/lean-svm build "Percolator.$1" "Percolator.$2" -o "$out/$3.so" --certify
  }
  compile LimitBook LimitBook.entry limit_book
  compile PropAmm PropAmm.entry propamm
  compile OracleAdapter Oracle.Adapter.dispatch oracle_adapter
  compile Core.Program Core.program percolator
)
shasum -a 256 -c market.sha256
