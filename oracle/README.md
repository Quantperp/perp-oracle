# Running the portfolio oracle

[Percolator](https://github.com/aeyakovenko/percolator-lean) is a perpetual futures engine for Solana. Run a market priced by a trader’s portfolio score. The publisher calculates the score, a verifier checks it, and a relay sends the signed reading to Percolator’s Custom oracle adapter.

The example uses live public data and executes trades in LiteSVM. It needs no funded wallet or Quantperp service. Each run starts a new round at 100, so its score can differ from an existing market.

## Build and test

Use Rust 1.97.1 with Cargo, Git, Bash, shasum, a C toolchain and Lean 4.36.0 with Lake on your PATH. From a clean checkout, run `cd oracle` once. Run every command below in that directory.

```sh
git init -q .percolator
git -C .percolator fetch --depth=1 https://github.com/aeyakovenko/percolator-lean.git 1ca436a9cfbe688bbb1c8f89a90acb5bc5bb0419
git -C .percolator checkout --detach FETCH_HEAD
bash build-market.sh
export LEAN_SVM_DIR="$PWD/.percolator/.lake/packages/lean-svm"
(cd "$LEAN_SVM_DIR" && lake build LeanSVM lean-svm)
bash build.sh
cargo test --locked
```

Lake fetches the compiler pinned by Percolator. The build checks all six binaries against [market.sha256](market.sha256) and [feed.sha256](feed.sha256). See the [source build record](BUILD.md) for the upstream comparison and compiler results.

## Run a market

```sh
cargo run --locked -- flood
cargo run --locked -- flood --watch 3
```

The first command opens a long and a short in separate VMs. After the mark moves, each side closes and the runner reconciles payouts and balances. Look for both exit lines with `vault 0` and a successful process exit. Watch mode prints three readings without opening orders. Scores and marks in the output are in millionths. The mark can lag when Percolator limits a move.

Choose a name from [markets.json](markets.json) or use `all`. Solana portfolios need at least five minutes of pool observations. Pricing, reconciliation or freshness failures can stop a run.

## Verifier

The default command starts a second Rust process. It fetches its own data, calculates a reference score and signs only matching transactions. Each side of each market gets a fresh key. The processes exchange bounded messages over standard input and output. The verifier exits when the pipe closes.

For a separate read-only container, use Docker.

```sh
./docker-live.sh flood
./docker-live.sh all --watch 3
```

The container runs as a non-root user with no host mounts, no published ports and all Linux capabilities dropped. Both readers use the same code, administrator and potentially the same public data providers. This checks process separation and agreement, without establishing independent operation.

## Data and availability

- Hyperliquid supplies account value and profit. The change in equity after transfers must agree with profit within $0.01. Unknown transfer types stop the check.
- Solana balances and wallet history use finalized data. Pool observations use confirmed data. Native and wrapped SOL use a Hyperliquid mark checked against Coinbase within 0.5%. USELESS and STONK use five-minute averages from two pools per token, with a 2% tolerance. USDC, USDT and USD1 count as $1 each. Other tokens are excluded.
- The host prefers Solana public RPC. Docker prefers PublicNode. Both can fall back to the other for supported reads. PublicNode refused owner scans during testing, so the defaults rely on Solana public RPC for that method.

Public providers can rate-limit requests. For repeated checks, set `SOLANA_READ_RPC` and optionally `SOLANA_READ_FALLBACK` in the host environment. Choose endpoints that support finalized account reads, token-account discovery and transaction history. The Docker verifier uses its own public endpoints. A host setting alone cannot guarantee availability for both readers.

An HTTP 429 can be followed by a successful retry. A warmup, an open order or a partial list of exits alone does not establish a complete run. For `all`, check seven markets, fourteen exits, empty vaults and exit code zero.

The Rust reader stops when it cannot reconcile a balance change. Wallet discovery covers both token programs. A snapshot supports at most 99 tracked accounts including the wallet. A full page of ledger events, incomplete transaction history or a gap over 60 seconds in the five-minute price window can prevent a reading. Restarting creates a new round. The client does not resume a previous round.

## What the score means

A round requires at least $1,000 in tracked value. Each step adds 100 times the change in profit divided by the largest of prior value, current value less that profit, the trailing seven-day sampled average and $25,000. Deposits and withdrawals are excluded from profit. See [score arithmetic](src/score.rs).

The client rejects inputs aged 30 seconds or more. The publisher separately rejects an oldest input aged 75 slots or more. At 400 ms per slot in LiteSVM, that is about 30 seconds. Actual slot times vary. The maximum rounded move is 25 points per step, including for accounts with gains or losses above $180,000. A nonpositive score or seven days below the opening minimum ends a round. A terminal zero cannot be published as a valid price. The VM tests exercise wind-down at the last accepted mark after expiry.

## What is verified

[Publisher.write](Publisher.lean) requires two signatures, pins the verifier on first write, checks price bands and recomputes the reference step from signed profit and capital. The program requires both opening scores to equal 100 exactly. Later proposals must be within 0.01 point of the reference. [Feed.publish](Feed.lean) preserves the observation slot when relaying an accepted update. [FeedProperties.lean](FeedProperties.lean) proves bounds and same-slot rejection for the acceptance predicate.

Wallet attribution, round selection, raw prices and transfer classification remain off-chain inputs. Ordinary closes with live data provide no evidence of a natural liquidation or round ending. The deterministic suite covers liquidation, expiry, partial fills and withdrawals.

[Instruction specification](SPEC.md) · [Apache-2.0](../LICENSE) · [Upstream credits](../NOTICE)

## Code map

- [Score and round rules](src/score.rs) use integer microdollars. The signed profit change is scaled in 128 bits before rounding.
- [Data sources](src/data.rs), [wallet history](src/wallet.rs) and [pool prices](src/pools.rs) produce the observations.
- [Transaction verification](src/publish.rs) rebuilds the expected message from the second reader’s report before signing.
- [Market runner](src/market.rs) loads the six pinned programs, routes orders and reconciles withdrawals.
