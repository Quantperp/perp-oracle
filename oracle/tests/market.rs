use anyhow::Result;
use quantperp_oracle::{
    market::Market,
    publish::Authority,
    score::{Reading, Round},
};
fn input(at: u64, pnl: i64) -> Reading {
    Reading {
        at,
        oldest: at,
        value: 1_000_000_000_000 + pnl,
        pnl,
        quotes: [0; 6],
    }
}
#[test]
fn real_programs() -> Result<()> {
    let mut a = Authority::default();
    let mut m = Market::new()?;
    let mut round = Round::default();
    for (at, pnl, expected) in [
        (1800000000000, 0, 100000000),
        (1800000010000, 5000000000, 100500000),
    ] {
        let p = round.advance(input(at, pnl), at)?;
        assert_eq!(
            m.observe(p, p, at, a.address(), |tx| a.sign(tx, p, p, at))?,
            expected
        );
    }
    Ok(())
}
#[test]
fn long_short_settlement() -> Result<()> {
    for buy in [true, false] {
        for (lots, book, expired) in [(1, 1, false), (1, 0, false), (2, 1, false), (4, 1, true)] {
            let mut a = Authority::default();
            let mut m = Market::new()?;
            let mut round = Round::default();
            let start = 1800000000000;
            for (at, pnl) in [(start, 0), (start + 10000, 5000000000)] {
                let p = round.advance(input(at, pnl), at)?;
                m.observe(p, p, at, a.address(), |tx| a.sign(tx, p, p, at))?;
                if at == start {
                    m.open(buy, lots, book, at)?;
                }
            }
            let before = m.vault()?;
            assert!(m.close(start + 40000, false).is_err());
            assert_eq!(before, m.vault()?);
            let paid = m.close(start + if expired { 200000 } else { 10000 }, expired)?;
            assert_eq!(paid.iter().sum::<u64>(), before);
            assert_eq!(m.vault()?, 0);
            assert!(m.close(start + 200000, expired).is_err());
        }
    }
    Ok(())
}
#[test]
fn verifier_binds_transaction_and_rejects_replay() -> Result<()> {
    let mut m = Market::new()?;
    let mut signer = Authority::default();
    let at = 1800000000000;
    let p = Round::default().advance(input(at, 0), at)?;
    m.observe(p, p, at, signer.address(), |tx| {
        let mut wrong = tx.clone();
        wrong.message.instructions[1].data[0] ^= 1;
        assert!(signer.sign(&mut wrong, p, p, at).is_err());
        let mut unsigned = tx.clone();
        unsigned.signatures[1] = Default::default();
        assert!(signer.sign(&mut unsigned, p, p, at).is_err());
        {
            let mut bad = p;
            bad.score += 1;
            assert!(signer.sign(tx, bad, p, at).is_err());
        }
        assert!(signer.sign(tx, p, p, at + 30000).is_err());
        let mut replay = tx.clone();
        signer.sign(tx, p, p, at)?;
        assert!(signer.sign(&mut replay, p, p, at).is_err());
        Ok(())
    })?;
    Ok(())
}
#[test]
fn rejected_orders_and_catch_up_preserve_collateral() -> Result<()> {
    let mut m = Market::new()?;
    let mut a = Authority::default();
    let mut round = Round::default();
    let at = 1800000000000;
    let p = round.advance(input(at, 0), at)?;
    m.observe(p, p, at, a.address(), |tx| a.sign(tx, p, p, at))?;
    for (lots, book) in [(0, 1), (5, 1), (4, 0), (2, 2)] {
        assert!(m.open(true, lots, book, at).is_err());
        assert_eq!(m.vault()?, 0);
    }
    m.open(true, 1, 1, at)?;
    let before = m.vault()?;
    for i in 1..=2 {
        let t = at + i * 10000;
        let p = round.advance(input(t, 14000000000), t)?;
        let mark = m.observe(p, p, t, a.address(), |tx| a.sign(tx, p, p, t))?;
        if i == 1 {
            assert!(mark < p.score);
            assert!(m.close(t, false).is_err());
            assert_eq!(before, m.vault()?);
        } else {
            assert_eq!(mark, p.score);
            m.close(t, false)?;
        }
    }
    Ok(())
}
#[test]
fn big_account_limits_match_lean() -> Result<()> {
    let mut a = Authority::default();
    let mut m = Market::new()?;
    let t = 1800000000000;
    let mut r = Round::default();
    let mut p = r.advance(input(t, 0), t)?;
    m.observe(p, p, t, a.address(), |tx| a.sign(tx, p, p, t))?;
    for (capital, delta) in [
        (1000000000000u64, 200000000000i64),
        (10000000000000000, 2500000000000000),
        (9999999999999999, 2345678901234567),
        (10000000000000000, 2499999949999999),
    ] {
        for profit in [delta, -delta] {
            p.at += 4000;
            p.oldest = p.at;
            p.profit = profit;
            p.capital = capital;
            let shift =
                (i128::from(delta) * 100000000 + i128::from(capital / 2)) / i128::from(capital);
            p.score = (i128::from(p.score) + i128::from(profit.signum()) * shift).try_into()?;
            m.observe(p, p, p.at, a.address(), |tx| a.sign(tx, p, p, p.at))?;
        }
        assert_eq!(p.score, 100000000);
    }
    Ok(())
}
