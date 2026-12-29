use crate::{
    data::{Coin, list, now, num, text},
    pools::{Pools, SOL, USD, rpc},
    publish::CLOCK,
    score::{Reading, fresh},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PROGRAMS: [&str; 2] = [
    "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
    "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
];
type Holdings = BTreeMap<String, (String, u64)>;
struct Snapshot {
    balances: Holdings,
    slot: u64,
    at: u64,
}
#[derive(Default)]
pub struct Wallet {
    previous: Option<Snapshot>,
    last_value: i64,
    pnl: i64,
    listed: u64,
    discovered: BTreeSet<String>,
}
fn tracked(m: &str, coins: &[Coin; 2]) -> bool {
    m == SOL || USD.contains(&m) || coins.iter().any(|c| c.mint == m)
}
fn snapshot(wallet: &str, coins: &[Coin; 2], discovered: &BTreeSet<String>) -> Result<Snapshot> {
    let mut keys = discovered.clone();
    keys.insert(wallet.into());
    ensure!(keys.len() < 100, "wallet needs multiple snapshots");
    let mut names: Vec<_> = keys.into_iter().collect();
    names.push(CLOCK.to_string());
    let res = rpc(
        "getMultipleAccounts",
        json!([names,{"encoding":"jsonParsed","commitment":"finalized"}]),
    )?;
    let rows = list(&res["value"])?;
    ensure!(rows.len() == names.len(), "incomplete wallet snapshot");
    let at = num(&rows[names.len() - 1]["data"]["parsed"]["info"]["unixTimestamp"])?
        .checked_mul(1000)
        .context("clock overflow")?;
    fresh(at, at, now()?)?;
    let mut balances = Holdings::new();
    for (name, row) in names[..names.len() - 1].iter().zip(rows) {
        if name == wallet {
            balances.insert(name.clone(), (SOL.into(), num(&row["lamports"])?));
        } else if !row.is_null() {
            let info = &row["data"]["parsed"]["info"];
            let mint = text(&info["mint"])?;
            ensure!(
                info["owner"] == wallet
                    && PROGRAMS.contains(&text(&row["owner"])?)
                    && tracked(mint, coins),
                "unexpected token account"
            );
            balances.insert(
                name.clone(),
                (mint.into(), text(&info["tokenAmount"]["amount"])?.parse()?),
            );
        }
    }
    Ok(Snapshot {
        balances,
        slot: num(&res["context"]["slot"])?,
        at,
    })
}
fn worth(mint: &str, raw: i128, q: [u64; 6], coins: &[Coin; 2], side: usize) -> Result<i128> {
    if USD.contains(&mint) {
        return Ok(raw);
    }
    let (px, scale) = if mint == SOL {
        (q[side], 9)
    } else {
        let i = coins
            .iter()
            .position(|c| c.mint == mint)
            .context("unpriced mint")?;
        (q[2 + 2 * i + side], coins[i].decimals + coins[i].exp)
    };
    Ok(raw.checked_mul(px.into()).context("valuation overflow")? / 10i128.pow(scale))
}
// Reconcile every changed balance to finalized transaction history before advancing.
fn flows(
    wallet: &str,
    prev: &Snapshot,
    next: &Snapshot,
    q: [u64; 6],
    coins: &[Coin; 2],
    side: usize,
    pools: &Pools,
) -> Result<i128> {
    if prev.balances == next.balances {
        return Ok(0);
    }
    let mut signatures = BTreeSet::new();
    for addr in prev
        .balances
        .keys()
        .chain(next.balances.keys())
        .collect::<BTreeSet<_>>()
    {
        if addr != wallet && prev.balances.get(addr) == next.balances.get(addr) {
            continue;
        }
        let result = rpc(
            "getSignaturesForAddress",
            json!([addr,{"commitment":"finalized","limit":1000}]),
        )?;
        let rows = list(&result)?;
        ensure!(
            rows.len() < 1000 || num(&rows[999]["slot"])? <= prev.slot,
            "incomplete history"
        );
        for row in rows {
            let slot = num(&row["slot"])?;
            if slot > prev.slot && slot <= next.slot {
                signatures.insert((slot, text(&row["signature"])?.to_owned()));
            }
        }
    }
    let mut held = prev.balances.clone();
    let mut sum = 0;
    for (slot, sig) in signatures {
        let tx = rpc(
            "getTransaction",
            json!([sig,{"commitment":"finalized","encoding":"jsonParsed","maxSupportedTransactionVersion":0}]),
        )?;
        ensure!(
            num(&tx["slot"])? == slot && tx["transaction"]["signatures"][0] == sig,
            "transaction mismatch"
        );
        let keys = list(&tx["transaction"]["message"]["accountKeys"])?;
        let meta = &tx["meta"];
        let mut moves = BTreeMap::<String, i128>::new();
        if let Some(i) = keys.iter().position(|k| k["pubkey"] == wallet) {
            let before = num(&meta["preBalances"][i])?;
            let after = num(&meta["postBalances"][i])?;
            ensure!(
                held.get(wallet).map(|v| v.1) == Some(before),
                "SOL history gap"
            );
            held.insert(wallet.into(), (SOL.into(), after));
            let fee = if i == 0 { num(&meta["fee"])? } else { 0 };
            moves.insert(
                SOL.into(),
                i128::from(after) - i128::from(before) + i128::from(fee),
            );
        }
        let mut tokens = BTreeMap::<String, (String, [u64; 2])>::new();
        for (i, field) in ["preTokenBalances", "postTokenBalances"].iter().enumerate() {
            for row in list(&meta[*field])? {
                let mint = text(&row["mint"])?;
                if row["owner"] != wallet || !tracked(mint, coins) {
                    continue;
                }
                let addr = text(
                    &keys
                        .get(usize::try_from(num(&row["accountIndex"])?)?)
                        .context("account missing")?["pubkey"],
                )?;
                let entry = tokens.entry(addr.into()).or_insert((mint.into(), [0; 2]));
                ensure!(entry.0 == mint, "mint changed");
                entry.1[i] = text(&row["uiTokenAmount"]["amount"])?.parse()?;
            }
        }
        for (addr, (mint, [before, after])) in tokens {
            ensure!(
                held.get(&addr).map_or(0, |v| v.1) == before,
                "token history gap"
            );
            held.insert(addr, (mint.clone(), after));
            *moves.entry(mint).or_default() += i128::from(after) - i128::from(before);
        }
        let time = num(&tx["blockTime"])?
            .checked_mul(1000)
            .context("bad block time")?;
        ensure!(
            now()?.abs_diff(time) < 30000,
            "historical price unavailable"
        );
        for (mint, amount) in moves {
            if amount == 0 {
                continue;
            }
            if let Some(idx) = coins.iter().position(|c| c.mint == mint) {
                let c = &coins[idx];
                let paid = pool_money(&tx, c, amount, pools, q, coins, side)?;
                let band = pools.band(idx, side, time);
                sum += token_flow(
                    amount,
                    10i128.pow(c.decimals + c.exp),
                    paid,
                    band,
                    worth(&mint, amount, q, coins, side)?,
                )?;
            } else {
                sum += worth(&mint, amount, q, coins, side)?;
            }
        }
    }
    held.retain(|_, v| v.1 > 0);
    let mut target = next.balances.clone();
    target.retain(|_, v| v.1 > 0);
    ensure!(held == target, "unreconciled wallet movement");
    Ok(sum)
}
impl Wallet {
    pub fn discover(&mut self, wallet: &str, coins: &[Coin; 2]) -> Result<()> {
        let mut keys = BTreeSet::new();
        for program in PROGRAMS {
            let result = rpc(
                "getTokenAccountsByOwner",
                json!([wallet,{"programId":program},{"encoding":"jsonParsed","commitment":"finalized"}]),
            )?;
            for a in list(&result["value"])? {
                if tracked(
                    text(&a["account"]["data"]["parsed"]["info"]["mint"])?,
                    coins,
                ) {
                    keys.insert(text(&a["pubkey"])?.into());
                }
            }
        }

        self.discovered = keys;
        self.listed = now()?;
        Ok(())
    }

    pub fn sample(
        &mut self,
        wallet: &str,
        coins: &[Coin; 2],
        quotes: [u64; 6],
        reference: bool,
        pools: &Pools,
    ) -> Result<Reading> {
        let side = usize::from(reference);
        let at = now()?;
        if at.saturating_sub(self.listed) >= 600000 {
            self.discover(wallet, coins)?;
        }
        let next = snapshot(wallet, coins, &self.discovered)?;
        let mut value = 0i128;
        for (mint, raw) in next.balances.values() {
            value += worth(mint, (*raw).into(), quotes, coins, side)?;
        }
        let pnl = if let Some(prev) = &self.previous {
            ensure!(next.slot >= prev.slot, "wallet snapshot regressed");
            i128::from(self.pnl) + value
                - i128::from(self.last_value)
                - flows(wallet, prev, &next, quotes, coins, side, pools)?
        } else {
            0
        };
        let reading = Reading {
            value: value.try_into()?,
            at,
            oldest: next.at.min(at),
            pnl: pnl.try_into()?,
            quotes,
        };
        fresh(at, reading.oldest, now()?)?;
        self.previous = Some(next);
        self.pnl = reading.pnl;
        self.last_value = reading.value;

        Ok(reading)
    }
}

// Use the pool's actual consideration only for a matched two-sided swap.
// A favorable outlier is clipped to the observed band. Allow 1% for fees on the other side.
fn token_flow(
    amount: i128,
    scale: i128,
    paid: Option<i128>,
    band: Option<(i128, i128)>,
    fallback: i128,
) -> Result<i128> {
    let size = amount.abs();
    let Some((lo, hi)) = band else {
        return Ok(paid.map_or(fallback, |n| n * amount.signum()));
    };
    let product = |price: i128| size.checked_mul(price).context("token movement overflow");
    let value = if let Some(paid) = paid {
        let low = product(lo)?
            .checked_mul(if amount > 0 { 10000 } else { 9900 })
            .context("price overflow")?
            / 10000
            / scale;
        let high = product(hi)?
            .checked_mul(if amount > 0 { 10100 } else { 10000 })
            .context("price overflow")?
            / 10000
            / scale;
        paid.clamp(low, high)
    } else {
        product(lo + hi)? / 2 / scale
    };
    Ok(amount.signum() * value)
}

struct Transfer<'a> {
    mint: &'a str,
    from: &'a str,
    to: &'a str,
    amount: i128,
}
fn pool_money(
    tx: &Value,
    c: &Coin,
    amount: i128,
    pools: &Pools,
    q: [u64; 6],
    coins: &[Coin; 2],
    side: usize,
) -> Result<Option<i128>> {
    let meta = &tx["meta"];
    let keys = list(&tx["transaction"]["message"]["accountKeys"])?;
    let mut mints = BTreeMap::new();
    for name in ["preTokenBalances", "postTokenBalances"] {
        for r in list(&meta[name])? {
            let a = keys
                .get(usize::try_from(num(&r["accountIndex"])?)?)
                .context("missing key")?;
            mints.insert(text(&a["pubkey"])?, text(&r["mint"])?);
        }
    }
    let mut quantity = 0i128;
    let mut usd = 0i128;
    let Some(groups) = meta["innerInstructions"].as_array() else {
        return Ok(None);
    };
    for group in groups {
        let mut parents = vec![0usize];
        let mut legs = vec![Vec::<Transfer>::new()];
        for op in list(&group["instructions"])? {
            let Some(depth) = op["stackHeight"].as_u64() else {
                return Ok(None);
            };
            ensure!(
                (2..=16).contains(&depth) && depth as usize <= parents.len() + 1,
                "invalid invocation depth"
            );
            parents.truncate(depth as usize - 1);
            let parent = parents[parents.len() - 1];
            parents.push(legs.len());
            legs.push(vec![]);
            if !PROGRAMS.contains(&text(&op["programId"])?)
                || !op["parsed"]["type"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("transfer"))
            {
                continue;
            }
            let info = &op["parsed"]["info"];
            let from = text(&info["source"])?;
            let to = text(&info["destination"])?;
            let Some(mint) = info["mint"]
                .as_str()
                .or_else(|| mints.get(from).copied())
                .or_else(|| mints.get(to).copied())
            else {
                continue;
            };
            let n = info["amount"]
                .as_str()
                .or_else(|| info["tokenAmount"]["amount"].as_str())
                .context("missing transfer size")?
                .parse::<u64>()?;
            legs[parent].push(Transfer {
                mint,
                from,
                to,
                amount: n.into(),
            });
        }
        for pair in legs {
            let Some(base) = pair
                .iter()
                .filter(|t| t.mint == c.mint)
                .max_by_key(|t| t.amount)
            else {
                continue;
            };
            let Some(quote) = pair
                .iter()
                .filter(|t| t.mint == SOL || USD.contains(&t.mint))
                .max_by_key(|t| t.amount)
            else {
                continue;
            };
            let bought = pools.listed(c, base.from, quote.to);
            let sold = pools.listed(c, quote.from, base.to);
            if !bought && !sold {
                continue;
            }
            if bought == sold || bought != (amount > 0) {
                return Ok(None);
            }
            quantity += base.amount;
            usd += worth(quote.mint, quote.amount, q, coins, side)?;
        }
    }
    let size = amount.abs();
    if quantity == 0 || quantity * 100 < size * 90 || quantity * 100 > size * 115 {
        return Ok(None);
    }
    Ok(Some(
        usd.checked_mul(size).context("swap overflow")? / quantity,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_valuation_and_swap_clipping() -> Result<()> {
        let q = [
            100000000,
            100100000,
            20000000000,
            20000000000,
            40000000000,
            40000000000,
        ];
        let coins = crate::data::config()?.coins;
        assert_eq!(worth(SOL, 1000000000, q, &coins, 1)?, 100100000);
        assert_eq!(worth(&coins[0].mint, 1000000, q, &coins, 0)?, 2000000);
        assert_eq!(worth(&coins[1].mint, 1000000000, q, &coins, 1)?, 4000000);
        assert!(worth("unknown", 1, q, &coins, 0).is_err());
        for (amount, paid, n) in [
            (100, 1, 10000),
            (100, 50000, 10201),
            (-100, 1, -9900),
            (-100, 50000, -10100),
        ] {
            assert_eq!(token_flow(amount, 1, Some(paid), Some((100, 101)), 0)?, n);
        }
        Ok(())
    }
}
