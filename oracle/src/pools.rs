use crate::{
    data::{Coin, hl, list, now, request, text},
    publish::CLOCK,
    score::{fresh, micro, prices},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use num_bigint::BigUint;
use serde_json::{Value, json};
use solana_address::Address;
use std::collections::{HashMap, VecDeque};
pub const SOL: &str = "So11111111111111111111111111111111111111112";
pub const USD: [&str; 3] = [
    "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
    "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
    "USD1ttGY1N17NEEHLmELoaybftRBUSErhqYiQzvEmuB",
];
const CPMM: &str = "CPMMoo8L3F4NbTegBCKVNunggL7H1ZpdTHKxQB5qKP1C";
const PUBLIC: &str = "https://api.mainnet-beta.solana.com";
const BACKUP: &str = "https://solana-rpc.publicnode.com";
pub fn rpc(method: &str, params: Value) -> Result<Value> {
    let primary = std::env::var("SOLANA_READ_RPC").unwrap_or_else(|_| PUBLIC.into());
    let other = std::env::var("SOLANA_READ_FALLBACK").unwrap_or_else(|_| {
        if primary == BACKUP {
            PUBLIC.into()
        } else {
            BACKUP.into()
        }
    });
    for url in [primary, other] {
        if method == "getTokenAccountsByOwner" && url == BACKUP {
            continue;
        }
        let body = json!({"jsonrpc":"2.0","method":method,"params":params,"id":1});
        if let Ok(mut reply) = request(&url, Some(&body))
            && !reply["result"].is_null()
            && reply["id"] == 1
        {
            return Ok(reply["result"].take());
        }
    }
    bail!("RPC unavailable for {method}")
}
fn key(d: &[u8], i: usize) -> String {
    Address::new_from_array(d[i..i + 32].try_into().expect("checked layout")).to_string()
}
fn word(d: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(d[i..i + 8].try_into().expect("checked layout"))
}
type Accounts = HashMap<String, (String, Vec<u8>)>;
fn accounts(keys: &[String]) -> Result<(u64, Accounts)> {
    let mut names = keys.to_owned();
    names.push(CLOCK.to_string());
    let res = rpc(
        "getMultipleAccounts",
        json!([names,{"encoding":"base64","commitment":"confirmed"}]),
    )?;
    let rows = list(&res["value"])?;
    ensure!(rows.len() == names.len(), "incomplete pool snapshot");
    let mut data = Accounts::new();
    for (k, v) in names.into_iter().zip(rows) {
        data.insert(
            k,
            (
                text(&v["owner"])?.into(),
                STANDARD.decode(text(&v["data"][0])?)?,
            ),
        );
    }
    let clock = &data[&CLOCK.to_string()].1;
    ensure!(clock.len() == 40, "wrong clock");
    let at = word(clock, 32)
        .checked_mul(1000)
        .context("clock overflow")?;
    let t = now()?;
    ensure!(at <= t && t - at < 20000, "old pool snapshot");
    Ok((at, data))
}
fn price(c: &Coin, pool: &str, all: &Accounts, sol: u64) -> Result<u64> {
    let (owner, d) = all.get(pool).context("missing pool")?;
    let (a, b, n, den) = match (owner.as_str(), d.len()) {
        ("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc", 653)
        | ("CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK", 1544) => {
            let (i, j, s) = if d.len() == 653 {
                (101, 181, 65)
            } else {
                (73, 105, 253)
            };
            let sqrt = BigUint::from_bytes_le(&d[s..s + 16]);
            (
                key(d, i),
                key(d, j),
                &sqrt * &sqrt,
                BigUint::from(1u8) << 128usize,
            )
        }
        (CPMM, 637) => {
            let held = |idx, off| -> Result<BigUint> {
                let v = &all.get(&key(d, idx)).context("missing pool vault")?.1;
                ensure!(v.len() >= 165, "short vault");
                Ok(word(v, 64)
                    .checked_sub(word(d, off))
                    .and_then(|x| x.checked_sub(word(d, off + 16)))
                    .context("invalid reserves")?
                    .into())
            };
            (key(d, 168), key(d, 200), held(104, 349)?, held(72, 341)?)
        }
        _ => bail!("unknown pool layout"),
    };
    ensure!(n.bits() > 0 && den.bits() > 0, "empty pool");
    let (quote, n, den) = if a == c.mint {
        (b, n, den)
    } else {
        ensure!(b == c.mint, "wrong mint");
        (a, den, n)
    };
    let units = BigUint::from(10u64.pow(c.decimals + 9));
    let got = &units * n / den;
    let usd = if quote == SOL {
        got * sol / 1000u32
    } else {
        ensure!(USD.contains(&quote.as_str()), "unsupported quote");
        got * 1000000u32
    };
    Ok((usd * 10u64.pow(c.decimals + c.exp) / units / 1000000u32).try_into()?)
}
fn sol_pair() -> Result<(u64, u64, u64)> {
    let start = now()?;
    let raw = hl(json!({"type":"metaAndAssetCtxs","dex":""}))?;
    let idx = list(&raw[0]["universe"])?
        .iter()
        .position(|m| m["name"] == "SOL")
        .context("missing SOL")?;
    let res = request(
        "https://api.exchange.coinbase.com/products/SOL-USD/ticker",
        None,
    )?;
    let time = u64::try_from(
        chrono::DateTime::parse_from_rfc3339(text(&res["time"])?)?.timestamp_millis(),
    )?;
    let end = now()?;
    ensure!(time <= end && end - start < 4000, "SOL source lag");
    Ok((
        micro(text(&raw[1][idx]["markPx"])?)?.try_into()?,
        micro(text(&res["price"])?)?.try_into()?,
        time.min(start),
    ))
}
#[derive(Default)]
pub struct Pools {
    keys: Vec<String>,
    vaults: HashMap<String, [String; 2]>,
    samples: VecDeque<(u64, [u64; 6])>,
}
impl Pools {
    pub fn update(&mut self, coins: &[Coin; 2]) -> Result<Option<(u64, [u64; 6])>> {
        let names: Vec<_> = coins
            .iter()
            .flat_map(|c| [c.main_pool.clone(), c.check_pool.clone()])
            .collect();
        if self.keys.is_empty() {
            let (_, data) = accounts(&names)?;
            let mut keys = names.clone();
            for name in &names {
                let (owner, d) = data.get(name).context("pool not found")?;
                let (a, b) = match d.len() {
                    653 => (133, 213),
                    1544 => (137, 169),
                    637 => (72, 104),
                    _ => bail!("unknown pool size"),
                };
                self.vaults.insert(name.clone(), [key(d, a), key(d, b)]);
                if owner == CPMM && d.len() == 637 {
                    keys.extend([key(d, 72), key(d, 104)]);
                }
            }
            self.keys = keys;
        }
        let (sol, reference, at) = sol_pair()?;
        let (stamp, data) = accounts(&self.keys)?;
        let oldest = at.min(stamp);
        let time = now()?;
        fresh(time, oldest, time)?;
        let mut q = [sol, reference, 0, 0, 0, 0];
        for (i, p) in names.iter().enumerate() {
            q[i + 2] = price(&coins[i / 2], p, &data, q[i % 2])?;
        }
        prices(q)?;
        self.samples.push_back((time, q));
        while self.samples.len() > 1 && self.samples[1].0 <= time - 300000 {
            self.samples.pop_front();
        }
        Ok(average(&self.samples, time)?.map(|a| (oldest, a)))
    }
}
pub fn average(samples: &VecDeque<(u64, [u64; 6])>, time: u64) -> Result<Option<[u64; 6]>> {
    let start = time.checked_sub(300000).context("bad cutoff")?;
    let Some(&(mut t, mut q)) = samples.front() else {
        return Ok(None);
    };
    if t > start {
        return Ok(None);
    }
    let mut sums = [0u128; 4];
    for &(next, row) in samples.iter().skip(1) {
        ensure!(
            next > t && next <= time && next - t <= 60000,
            "gap in pool prices"
        );
        for i in 0..4 {
            sums[i] += u128::from(q[i + 2]) * u128::from(next.saturating_sub(t.max(start)));
        }
        t = next;
        q = row;
    }
    ensure!(t == time, "missing latest sample");
    for i in 0..4 {
        q[i + 2] = (sums[i] / 300000).try_into()?;
    }
    prices(q)?;
    Ok(Some(q))
}

impl Pools {
    pub fn band(&self, index: usize, side: usize, at: u64) -> Option<(i128, i128)> {
        let mut older = false;
        let mut later = false;
        let (mut low, mut high) = (u64::MAX, 0);
        for &(t, q) in &self.samples {
            if at.abs_diff(t) > 20000 {
                continue;
            }
            older |= t <= at;
            later |= t > at;
            let px = q[2 + 2 * index + side];
            low = low.min(px);
            high = high.max(px);
        }
        (older && later).then_some((low.into(), high.into()))
    }
    pub fn listed(&self, coin: &Coin, from: &str, to: &str) -> bool {
        [&coin.main_pool, &coin.check_pool].iter().any(|p| {
            self.vaults.get(*p).is_some_and(|v| {
                v[0] != v[1]
                    && from != to
                    && v.iter().any(|a| a == from)
                    && v.iter().any(|a| a == to)
            })
        })
    }
}
