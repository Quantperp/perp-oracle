use anyhow::Result;
use quantperp_oracle::{
    pools::average,
    score::{Reading, Round, START, fresh, micro, prices},
};
use std::collections::VecDeque;
const T: u64 = 1_800_000_000_000;
fn row(seconds: u64, value: i64, pnl: i64) -> Reading {
    let at = T + seconds * 1000;
    Reading {
        at,
        oldest: at,
        value,
        pnl,
        quotes: [0; 6],
    }
}
#[test]
fn exact_microdollars() -> Result<()> {
    for (s, n) in [
        ("-0.0000005", -1),
        ("1.00000049", 1_000_000),
        ("3433758.7464160002", 3433758746416),
        ("999.9999999", 1_000_000_000),
    ] {
        assert_eq!(micro(s)?, n);
    }
    for s in [
        "",
        ".",
        "-",
        "0.",
        "+1",
        "1e6",
        "1x",
        "99999999999999999999",
    ] {
        assert!(micro(s).is_err())
    }
    Ok(())
}
#[test]
fn time_and_pair_boundaries() {
    assert!(fresh(T, T, T + 29999).is_ok());
    for (at, old) in [(T, T - 30000), (T + 1, T), (T, T + 1), (T, 0)] {
        assert!(fresh(at, old, T).is_err());
    }
    let q = [10000, 10050, 10200, 10000, 10000, 10200];
    assert!(prices(q).is_ok());
    for (i, n) in [
        (0, 0),
        (1, 10051),
        (2, 10201),
        (3, 9999),
        (4, 0),
        (5, u64::MAX),
    ] {
        let mut bad = q;
        bad[i] = n;
        assert!(prices(bad).is_err());
    }
}
#[test]
fn directions_and_rounding() -> Result<()> {
    for sign in [-1, 1] {
        for (delta, points) in [(124, 0), (125, 1), (6_250_000_124, 25_000_000)] {
            let mut round = Round::default();
            let base = 10_000_000_000;
            round.advance(row(0, base, 0), T)?;
            let r = round.advance(row(1, base + sign * delta, sign * delta), T + 1000)?;
            assert_eq!(r.score as i64, START as i64 + sign * points);
        }
    }
    Ok(())
}
#[test]
fn seven_day_window_and_cash_flows() -> Result<()> {
    let mut round = Round::default();
    let big = 100_000_000_000;
    for (s, value, pnl, score, capital) in [
        (0, big, 0, START, 25_000_000_000),
        (60, big / 2, 0, START, big),
        (
            120,
            big / 2 + 750_000_000,
            750_000_000,
            101000000,
            big * 3 / 4,
        ),
        (
            604920,
            200_000_000_000,
            750_000_000,
            101000000,
            200_000_000_000,
        ),
    ] {
        let r = round.advance(row(s, value, pnl), T + s * 1000)?;
        assert_eq!((r.score, r.capital), (score, capital as u64));
    }
    Ok(())
}
#[test]
fn terminal_round_cannot_reopen() -> Result<()> {
    let mut r = Round::default();
    r.advance(row(0, 10_000_000_000, 0), T)?;
    r.advance(row(1, 0, 0), T + 1000)?;
    assert!(r.advance(row(604801, 0, 0), T + 604801000).is_err());
    assert!(
        r.advance(row(604802, 10_000_000_000, 0), T + 604802000)
            .is_err()
    );
    Ok(())
}
#[test]
fn large_accounts_and_rejections_are_atomic() -> Result<()> {
    let mut r = Round::default();
    let m = 1_000_000_000_000;
    assert!(r.advance(row(0, 999_999_999, 0), T).is_err());
    r.advance(row(0, m, 0), T)?;
    assert!(r.advance(row(0, m, 0), T).is_err());
    assert!(r.advance(row(1, 2 * m, m), T + 1000).is_err());
    let valid = r.advance(row(1, m + m / 5, m / 5), T + 1000)?;
    assert_eq!(valid.score, 120000000);
    Ok(())
}
#[test]
fn averages_require_five_minutes_without_gaps() -> Result<()> {
    let mut q = VecDeque::new();
    for i in 0..6 {
        q.push_back((T + 60000 * i, [100, 100, 20 + i, 20 + i, 50, 50]));
    }
    assert_eq!(average(&q, T + 300000)?, Some([100, 100, 22, 22, 50, 50]));
    q.remove(2);
    assert!(average(&q, T + 300000).is_err());
    q.pop_front();
    assert_eq!(average(&q, T + 300000)?, None);
    Ok(())
}

#[test]
fn small_capital_floor_and_average_expiry() -> Result<()> {
    let mut r = Round::default();
    let m = 1_000_000;
    r.advance(row(0, 300000 * m, 0), T)?;
    let x = r.advance(row(1, 303000 * m, 3000 * m), T + 1000)?;
    assert_eq!(x.score, 101000000);
    r.advance(row(2, 2000 * m, 3000 * m), T + 2000)?;
    let x = r.advance(row(60, 1000 * m, 2000 * m), T + 60000)?;
    assert_eq!(x.capital, 300000000000);
    let x = r.advance(row(604800, 1250 * m, 2250 * m), T + 604800000)?;
    assert_eq!(x.capital, 25000000000);
    assert_eq!(x.score, 101666667);
    Ok(())
}
#[test]
fn total_loss_is_terminal() -> Result<()> {
    let mut r = Round::default();
    for i in 0..4 {
        let loss = i as i64 * 6250000000;
        let step = r.advance(row(i, 25000000000 - loss, -loss), T + i * 1000)?;
        assert_eq!(step.score, START - i * 25000000);
    }
    assert!(r.advance(row(4, 0, -25000000000), T + 4000).is_err());
    assert!(r.advance(row(5, 25000000000, 0), T + 5000).is_err());
    Ok(())
}
