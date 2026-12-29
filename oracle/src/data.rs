use crate::score::{Reading, fresh, micro};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
pub fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .try_into()?)
}
#[derive(Deserialize)]
pub struct Config {
    pub portfolios: Vec<Portfolio>,
    pub coins: [Coin; 2],
}
#[derive(Deserialize)]
pub struct Portfolio {
    pub name: String,
    pub accounts: Vec<Account>,
}
#[derive(Deserialize)]
pub struct Account {
    pub kind: String,
    pub address: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coin {
    pub mint: String,
    pub decimals: u32,
    pub exp: u32,
    pub main_pool: String,
    pub check_pool: String,
}
pub fn config() -> Result<Config> {
    Ok(serde_json::from_str(include_str!("../markets.json"))?)
}
pub fn request(url: &str, body: Option<&Value>) -> Result<Value> {
    ensure!(url.starts_with("https://"), "HTTPS required");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .max_redirects(0)
        .build()
        .into();
    for attempt in 0..2 {
        let response = match body {
            Some(b) => agent.post(url).send_json(b),
            None => agent.get(url).call(),
        };
        match response {
            Ok(mut res) => {
                return Ok(res
                    .body_mut()
                    .with_config()
                    .limit(16 * 1024 * 1024)
                    .read_json()?);
            }
            Err(ureq::Error::StatusCode(429)) if attempt == 0 => {
                std::thread::sleep(Duration::from_secs(1))
            }
            Err(ureq::Error::StatusCode(code)) => bail!("HTTP {code}"),
            Err(e) => bail!("public data request failed: {e}"),
        }
    }
    bail!("rate limited")
}
pub fn hl(body: Value) -> Result<Value> {
    request("https://api.hyperliquid.xyz/info", Some(&body))
}
pub fn list(v: &Value) -> Result<&[Value]> {
    v.as_array().map(Vec::as_slice).context("expected list")
}
pub fn num(v: &Value) -> Result<u64> {
    v.as_u64().context("expected unsigned integer")
}
pub fn text(v: &Value) -> Result<&str> {
    v.as_str().context("expected string")
}
fn flow(user: &str, d: &Value) -> Result<i128> {
    let usd = |field: &str| -> Result<i128> {
        let v = &d[field];
        let n = micro(v.as_str().unwrap_or(&v.to_string()))?;
        ensure!(n >= 0, "negative flow");
        Ok(n.into())
    };
    let fee = || {
        if d["fee"].is_null() {
            Ok(0)
        } else {
            usd("fee")
        }
    };
    Ok(match text(&d["type"])? {
        "deposit" => usd("usdc")?,
        "withdraw" => -usd("usdc")? - fee()?,
        "rewardsClaim" => usd("amount")?,
        "vaultDeposit" => -usd("usdc")?,
        "vaultWithdraw" => {
            if d["netWithdrawnUsd"].is_null() {
                usd("usdc")?
            } else {
                usd("netWithdrawnUsd")?
            }
        }
        "send" | "spotTransfer" | "internalTransfer" | "subAccountTransfer" => {
            let to = text(&d["destination"])?.eq_ignore_ascii_case(user);
            let from = d["user"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case(user));
            ensure!(from || to, "unrelated transfer");
            let v = usd(if d["usdcValue"].is_null() {
                "usdc"
            } else {
                "usdcValue"
            })?;
            if from && to {
                0
            } else if to {
                v
            } else {
                -v - if d["feeToken"] == "USDC" { fee()? } else { 0 }
            }
        }
        "accountClassTransfer" | "cStakingTransfer" | "borrowLend" | "spotGenesis" => 0,
        _ => bail!("unknown ledger movement"),
    })
}
#[derive(Default)]
pub struct Venue {
    last: Option<Reading>,
    net: i128,
}
impl Venue {
    pub fn sample(&mut self, user: &str, reference: bool) -> Result<Reading> {
        let periods = hl(json!({"type":"portfolio","user":user}))?;
        let all = &list(&periods)?
            .iter()
            .find(|p| p[0] == "allTime")
            .context("no all-time history")?[1];
        let last = |key: &str| -> Result<(u64, i64)> {
            let v = list(&all[key])?.last().context("empty history")?;
            Ok((num(&v[0])?, micro(text(&v[1])?)?))
        };
        let (at, value) = last("accountValueHistory")?;
        let (time, pnl) = last("pnlHistory")?;
        ensure!(at == time, "venue times differ");
        let mut net = self.net;
        if let Some(prev) = self.last {
            ensure!(prev.at < at, "repeated venue time");
            let rows = hl(
                json!({"type":"userNonFundingLedgerUpdates","user":user,"startTime":prev.at,"endTime":at}),
            )?;
            let rows = list(&rows)?;
            ensure!(rows.len() < 2000, "incomplete ledger");
            let mut flows = 0;
            for item in rows {
                let t = num(&item["time"])?;
                if t > prev.at && t <= at {
                    flows += flow(user, &item["delta"])?;
                }
            }
            let change = i128::from(value) - i128::from(prev.value) - flows;
            ensure!(
                (change - i128::from(pnl) + i128::from(prev.pnl)).abs() <= 10000,
                "venue reconciliation failed"
            );
            net += change;
        }
        fresh(at, at, now()?)?;
        let row = Reading {
            value,
            pnl,
            at,
            oldest: at,
            quotes: [0; 6],
        };
        self.last = Some(row);
        self.net = net;
        Ok(Reading {
            pnl: if reference { net.try_into()? } else { pnl },
            ..row
        })
    }
}

use crate::{
    pools::Pools,
    score::{Report, Round},
    wallet::Wallet,
};
use std::collections::BTreeMap;
#[derive(Default)]
struct State {
    wallet: Wallet,
    venue: Venue,
    round: Round,
}
pub struct Reader {
    cfg: Config,
    pools: Pools,
    has_sol: bool,
    reference: bool,
    states: BTreeMap<String, State>,
}
impl Reader {
    pub fn new(name: &str, reference: bool) -> Result<Self> {
        let mut cfg = config()?;
        cfg.portfolios
            .retain(|d| name == "all" || d.name == format!("pf:{name}"));
        ensure!(!cfg.portfolios.is_empty(), "unknown market");
        let has_sol = cfg
            .portfolios
            .iter()
            .any(|p| p.accounts.iter().any(|a| a.kind == "solana"));
        let states = cfg
            .portfolios
            .iter()
            .map(|p| (p.name.clone(), State::default()))
            .collect();
        Ok(Self {
            cfg,
            pools: Pools::default(),
            has_sol,
            reference,
            states,
        })
    }
    pub fn warm(&mut self) -> Result<()> {
        if !self.has_sol {
            return Ok(());
        }
        let start = now()?;
        let mut scans = self
            .cfg
            .portfolios
            .iter()
            .flat_map(|p| {
                p.accounts
                    .iter()
                    .filter(|a| a.kind == "solana")
                    .map(|a| (&p.name, &a.address))
            })
            .peekable();
        let mut scan_at = start + 120_000;
        loop {
            if now()? >= scan_at
                && let Some(&(market, address)) = scans.peek()
            {
                let state = self.states.get_mut(market).context("unknown portfolio")?;
                match state.wallet.discover(address, &self.cfg.coins) {
                    Ok(()) => {
                        scans.next();
                    }
                    Err(e) => eprintln!("wallet discovery: {e}"),
                }
                scan_at = now()? + 15000;
            }
            match self.pools.update(&self.cfg.coins) {
                Ok(Some(_)) if scans.peek().is_none() => return Ok(()),
                Ok(Some(_)) => (),
                Ok(None) => (),
                Err(e) => eprintln!("warmup: {e}"),
            }
            if now()? - start > 480000 {
                bail!("pool warmup timeout")
            }
            std::thread::sleep(Duration::from_secs(9));
        }
    }
    pub fn sample(&mut self) -> Result<BTreeMap<String, Report>> {
        let mut out = BTreeMap::new();
        let prices = if self.has_sol {
            Some(
                self.pools
                    .update(&self.cfg.coins)?
                    .context("pool coverage lost")?,
            )
        } else {
            None
        };
        for p in &self.cfg.portfolios {
            let state = self.states.get_mut(&p.name).context("unknown portfolio")?;
            let mut row = Reading {
                value: 0,
                pnl: 0,
                at: u64::MAX,
                oldest: u64::MAX,
                quotes: [0; 6],
            };
            for a in &p.accounts {
                let x = match a.kind.as_str() {
                    "hyperliquid" => state
                        .venue
                        .sample(&a.address, self.reference)
                        .with_context(|| format!("{} venue", p.name))?,
                    "solana" => {
                        let (at, q) = prices.context("no pool data")?;
                        row.oldest = row.oldest.min(at);
                        row.quotes = q;
                        state
                            .wallet
                            .sample(&a.address, &self.cfg.coins, q, self.reference, &self.pools)
                            .with_context(|| format!("{} wallet", p.name))?
                    }
                    _ => bail!("unknown source"),
                };
                row.at = row.at.min(x.at);
                row.oldest = row.oldest.min(x.oldest);
                row.value = row.value.checked_add(x.value).context("value overflow")?;
                row.pnl = row.pnl.checked_add(x.pnl).context("pnl overflow")?;
            }
            out.insert(p.name.clone(), state.round.advance(row, now()?)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deposits_and_ledger_direction() -> Result<()> {
        let user = "0xabc";
        for (d, expected) in [
            (json!({"type":"deposit","usdc":"100"}), 100000000),
            (
                json!({"type":"withdraw","usdc":"100","fee":"1"}),
                -101000000,
            ),
            (
                json!({"type":"send","usdc":"2","destination":"0xABC"}),
                2000000,
            ),
            (
                json!({"type":"spotTransfer","user":user,"destination":"other","usdcValue":"3","feeToken":"USDC","fee":"0.01"}),
                -3010000,
            ),
            (
                json!({"type":"subAccountTransfer","user":user,"destination":user,"usdc":"3"}),
                0,
            ),
            (json!({"type":"accountClassTransfer"}), 0),
            (json!({"type":"vaultDeposit","usdc":"1"}), -1000000),
            (
                json!({"type":"vaultWithdraw","netWithdrawnUsd":"1.5"}),
                1500000,
            ),
        ] {
            assert_eq!(flow(user, &d)?, expected);
        }
        for d in [
            json!({"type":"unknown"}),
            json!({"type":"deposit"}),
            json!({"type":"withdraw","usdc":"-1"}),
        ] {
            assert!(flow(user, &d).is_err());
        }
        Ok(())
    }
}
