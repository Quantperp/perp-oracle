# Source build record

Built on 2026-12-29 UTC with Lean 4.36.0 (611c117b), Lake 5.0.0 and macOS arm64. The build began with empty output directories and clean upstream checkouts.

- [Percolator Lean](https://github.com/aeyakovenko/percolator-lean/tree/1ca436a9cfbe688bbb1c8f89a90acb5bc5bb0419) at `1ca436a9cfbe688bbb1c8f89a90acb5bc5bb0419`
- [lean-svm](https://github.com/aeyakovenko/lean-svm/tree/8393f43f591e5caf7a0b4e68725d0d231bc7bc44) at `8393f43f591e5caf7a0b4e68725d0d231bc7bc44`, compiled from source using Percolator’s pinned revision

Follow the [build instructions](README.md#build-and-test) to reproduce these files. [build-market.sh](build-market.sh) compiles the first four programs with `--certify`. Their byte sizes and SHA-256 digests matched [Percolator’s own manifest](https://github.com/aeyakovenko/percolator-lean/blob/1ca436a9cfbe688bbb1c8f89a90acb5bc5bb0419/programs.json). [build.sh](build.sh) compiles the two Quantperp programs with `--require-read-bounds`.

| Program | Bytes | Instructions | SHA-256 |
|---|---:|---:|---|
| `percolator.so` | 253872 | 31692 | `66e481611c5b5c295e50e5b0b9704564c3973d0c4a5dd17260407e4a7f498ccd` |
| `oracle_adapter.so` | 64976 | 8080 | `045b7e752a45d9603f54d25feb020be74d6ebf9ca6a2c79051946a1ae5d2bc91` |
| `propamm.so` | 19584 | 2406 | `14b7c4ad7c496d0c9cfcadc3e1867f7834c814d29ee15f79153c246630a3ffe3` |
| `limit_book.so` | 24968 | 3079 | `3343ade07f6aabef3312b5931936d8369457912fbced80818f69b1674786bc1a` |
| `feed.so` | 2200 | 233 | `478a40ffde9c8137d8768a63a423602486bbfb136015062446041b720c5a1a9e` |
| `publisher.so` | 3936 | 450 | `fedc0f25202e0fc382fddfed459f7322201912777d84e100603ea58e804f3c5e` |

The compiler passed ELF verification, lowering, optimization and refinement checks for all six programs. It certified account-data read bounds for the two Quantperp programs only. These results describe the local build. They do not verify a deployment or authenticate prices.
