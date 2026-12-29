use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const START: u64 = 100_000_000;
const WEEK: u64 = 604_800_000;
const MIN: i64 = 1_000_000_000;
const FLOOR: i64 = 25_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub at: u64,
    pub oldest: u64,
    pub value: i64,
    pub pnl: i64,
    pub quotes: [u64; 6],
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub at: u64,
    pub oldest: u64,
    pub score: u64,
    pub profit: i64,
    pub capital: u64,
    pub quotes: [u64; 6],
}
#[derive(Default)]
pub struct Round {
    last: Option<(Reading, u64)>,
    samples: VecDeque<(u64, i64)>,
    low: Option<u64>,
    ended: bool,
}
pub fn fresh(at: u64, oldest: u64, now: u64) -> Result<()> {
    ensure!(
        oldest > 0 && oldest <= at && at <= now && now - oldest < 30_000,
        "expired or future reading"
    );
    Ok(())
}
pub fn prices(q: [u64; 6]) -> Result<()> {
    if q == [0; 6] {
        return Ok(());
    }
    for (pair, k) in q.chunks_exact(2).zip([200u64, 50, 50]) {
        let lo = pair[0].min(pair[1]);
        let hi = pair[0].max(pair[1]);
        ensure!(
            lo > 0 && hi <= 1_000_000_000_000_000 && (hi - lo) * k <= lo,
            "price disagreement"
        );
    }
    Ok(())
}
impl Round {
    pub fn advance(&mut self, r: Reading, now: u64) -> Result<Report> {
        fresh(r.at, r.oldest, now)?;
        prices(r.quotes)?;
        ensure!(!self.ended, "round ended");
        let (mut score, mut capital, mut profit) = (i128::from(START), i128::from(FLOOR), 0i128);
        if let Some((prev, prior)) = self.last {
            ensure!(r.at / 400 > prev.at / 400, "slot did not advance");
            ensure!(
                (prev.quotes == [0; 6]) == (r.quotes == [0; 6]),
                "mode changed"
            );
            profit = i128::from(r.pnl) - i128::from(prev.pnl);
            let (sum, n) = self
                .samples
                .iter()
                .filter(|(t, _)| r.at - t < WEEK)
                .fold((0i128, 0i128), |(s, n), (_, v)| (s + i128::from(*v), n + 1));
            capital = capital
                .max(i128::from(prev.value))
                .max(i128::from(r.value) - profit)
                .max(sum / n.max(1));
            ensure!(capital <= 10_000_000_000_000_000, "capital out of range");
            let step = (profit.abs() * 100_000_000 + capital / 2) / capital;
            ensure!(step <= 25_000_000, "large move requires confirmation");
            score = i128::from(prior) + step * profit.signum();
        } else {
            ensure!(r.value >= MIN, "below opening minimum")
        }
        ensure!(score <= 1_000_000_000_000, "score out of range");
        if r.value < MIN {
            self.low.get_or_insert(r.at);
        } else {
            self.low = None;
        }
        if score <= 0 || self.low.is_some_and(|t| r.at - t >= WEEK) {
            self.ended = true;
            anyhow::bail!("round ended")
        }
        let report = Report {
            at: r.at,
            oldest: r.oldest,
            score: score.try_into()?,
            profit: profit.try_into()?,
            capital: capital.try_into()?,
            quotes: r.quotes,
        };
        while self.samples.front().is_some_and(|(t, _)| r.at - t >= WEEK) {
            self.samples.pop_front();
        }
        if self.samples.back().is_none_or(|(t, _)| r.at - t >= 60000) {
            self.samples.push_back((r.at, r.value));
        }
        self.last = Some((r, report.score));
        Ok(report)
    }
}
pub fn micro(s: &str) -> Result<i64> {
    let s = s.trim();
    let digits = s.strip_prefix('-').unwrap_or(s);
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, "0"));
    ensure!(
        !frac.is_empty()
            && frac
                .bytes()
                .chain(whole.bytes())
                .all(|b| b.is_ascii_digit()),
        "invalid decimal"
    );
    let mut v = i128::from(whole.parse::<u64>()?) * 1_000_000;
    for (byte, power) in frac.bytes().zip((0..6).rev()) {
        v += i128::from(byte - b'0') * 10_i128.pow(power);
    }
    if frac.as_bytes().get(6).is_some_and(|b| *b >= b'5') {
        v += 1;
    }
    Ok(if s.starts_with('-') { -v } else { v }.try_into()?)
}
