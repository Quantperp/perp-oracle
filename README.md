# Quantperp Oracle

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Runtime: LiteSVM](https://img.shields.io/badge/runtime-LiteSVM-5940ad)](oracle/README.md)
[![Source builds: SHA-256](https://img.shields.io/badge/source%20builds-SHA--256-236b56)](oracle/BUILD.md)

Quantperp Oracle turns a trader’s portfolio performance into a price for [Percolator](https://github.com/aeyakovenko/percolator-lean), a perpetual futures engine for Solana. A trader can close a Bitcoin long and open an Ether short while you keep one position on their overall performance.

This repository includes the Rust price readers, score calculator and verifier, two Lean programs, and a LiteSVM market runner. You can run both sides of a trade using public data without a funded wallet or a Quantperp server.

[Quick start](#quick-start) · [Verify](#verify) · [Markets](oracle/markets.json) · [Build record](oracle/BUILD.md) · [Program instructions](oracle/SPEC.md)

## Architecture

```mermaid
flowchart LR
  data["Public wallet and price data"]
  subgraph rust["Rust processes"]
    reader["Portfolio reader"]
    verifier["Verifier"]
  end
  subgraph vm["LiteSVM"]
    publisher["Publisher · Lean"]
    relay["Feed · Lean"]
    adapter["Custom oracle adapter"]
    market["Percolator market"]
  end
  data --> reader
  data --> verifier
  reader -->|Proposed score| publisher
  verifier -->|Checked signature| publisher
  publisher --> relay --> adapter --> market
```

The verifier fetches a second reading and reconstructs the transaction before signing. The publisher checks both signatures and the score calculation. The relay preserves the original observation slot so forwarding an old reading cannot make it fresh.

## Status

| Check | Result |
| --- | --- |
| Live public inputs | Seven [portfolio configurations](oracle/markets.json) across Solana and Hyperliquid |
| LiteSVM execution | Seven longs and seven shorts closed in separate VMs. All 14 vaults ended empty. |
| Docker verifier | All 14 exits recorded. Largest observed score difference was 0.000134 points. |
| Build reproduction | All six binaries matched the pinned hashes. Four match the upstream Percolator manifest. |

These results come from trades executed in LiteSVM. A new run starts a new round, so scores can differ from an existing market.

## Verify

| Component | What it checks |
| --- | --- |
| [Rust verifier](oracle/src/publish.rs) | Expected transaction contents, reference reading and replay protection |
| [Publisher](oracle/Publisher.lean) | Both opening scores equal 100. Later scores must agree within 0.01 point. |
| [Feed](oracle/Feed.lean) | Price bounds, observation age and slot order |
| [Lean proofs](oracle/FeedProperties.lean) | Bounds and same-slot rejection for the feed acceptance rule |

The client rejects data aged 30 seconds or more. The on-chain check rejects inputs aged 75 slots or more, roughly 30 seconds at 400 ms per slot.

**Trust boundary.** Both readers can use the same providers and run under the same operator. They can agree on an incorrect price. Wallet ownership, transfer classification and data completeness still depend on off-chain information.

## Quick start

Install Rust 1.97.1 and Lean 4.36.0 with Lake. Follow the [one-time source build](oracle/README.md#build-and-test) to fetch the pinned engine and compile the six programs. Then run these commands from `oracle/`.

```sh
# Observe three readings without placing orders
cargo run --locked -- flood --watch 3

# Open and close both sides of one market in LiteSVM
cargo run --locked -- flood

# Run all seven with the verifier in Docker
./docker-live.sh all
```

Allow at least five minutes for Solana pool prices to warm up. For a full run, check for 14 exit lines ending in `vault 0` and a successful process exit. [Runtime limits and troubleshooting](oracle/README.md#data-and-availability)

## Tests and coverage

From `oracle/` after the build, run the following checks.

```sh
shasum -a 256 -c feed.sha256 market.sha256
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The 21 Rust tests cover scoring, transfer handling, signing, stale readings, replay, partial fills, settlement and withdrawals. Liquidation and expiry use controlled conditions in LiteSVM. The [build record](oracle/BUILD.md) lists the compiler checks and their limits.

## Repository layout

| Path | Contents |
| --- | --- |
| [oracle/src](oracle/src) | Rust data readers, scoring, verification and market execution |
| [oracle/tests](oracle/tests) | Scoring and market integration tests |
| [oracle](oracle) | Lean programs and proofs, pinned hashes, build scripts and optional Docker runner |

## Documentation

[Setup and scoring](oracle/README.md) · [Accounts and instructions](oracle/SPEC.md) · [Reproducible builds](oracle/BUILD.md)

## Contributing and security

Include the failing case and a regression test with changes to scoring or settlement. Report sensitive findings privately to the maintainers. Keep wallet keys and private RPC URLs out of issues and logs.

## License

[Apache-2.0](LICENSE). See [NOTICE](NOTICE) for Percolator and lean-svm credits. Quantperp is an independent project.
