use crate::{
    publish::{CLOCK, PUBLISHER, write},
    score::{Report, fresh},
};
use anyhow::{Context, Result, anyhow, ensure};
use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_address::Address as Key;
use solana_clock::Clock;
use solana_instruction::{AccountMeta as Meta, Instruction as Ix};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_system_interface::instruction::create_account;
use solana_transaction::Transaction;
use std::rc::Rc;

const TOKEN: Key = Key::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const ATA: Key = Key::from_str_const("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
const SYS: Key = Key::from_str_const("11111111111111111111111111111111");
const IXS: Key = Key::from_str_const("Sysvar1nstructions1111111111111111111111111");
const U: u64 = 1_000_000;
fn r(k: Key) -> Meta {
    Meta::new_readonly(k, false)
}
fn w(k: Key) -> Meta {
    Meta::new(k, false)
}
fn s(k: Key) -> Meta {
    Meta::new_readonly(k, true)
}
fn ws(k: Key) -> Meta {
    Meta::new(k, true)
}
fn ix(id: Key, accounts: Vec<Meta>, prefix: &[u8], words: &[u64]) -> Ix {
    let mut data = prefix.to_vec();
    data.extend(words.iter().flat_map(|n| n.to_le_bytes()));
    Ix {
        program_id: id,
        accounts,
        data,
    }
}
fn load(vm: &mut LiteSVM, name: &str, id: Key) -> Result<Key> {
    let file = format!("build/{name}.so");
    let bytes = std::fs::read(&file).context("Build the Lean programs first")?;
    let pin = format!("{:x}  {file}", Sha256::digest(&bytes));
    ensure!(
        include_str!("../feed.sha256")
            .lines()
            .chain(include_str!("../market.sha256").lines())
            .any(|p| p == pin),
        "wrong build for {name}"
    );
    vm.add_program(id, &bytes).map_err(|e| anyhow!("{e:?}"))?;
    Ok(id)
}
struct User {
    owner: Rc<Keypair>,
    p: Key,
    t: Key,
}
pub struct Market {
    vm: LiteSVM,
    payer: Keypair,
    writer: Keypair,
    output: Rc<Keypair>,
    gate: Key,
    core: Key,
    oracle: Key,
    book: Key,
    amm: Key,
    mint: Key,
    dex: Key,
    market: Key,
    adapter: Key,
    vault: Key,
    auth: Key,
    users: Vec<User>,
    ctx: [Key; 2],
    mark: u64,
    at: u64,
    position: Option<Position>,
    target: u64,
}
impl Market {
    pub fn new() -> Result<Self> {
        let mut vm = LiteSVM::new();
        let payer = Keypair::new();
        vm.airdrop(&payer.pubkey(), 10_000_000_000)
            .map_err(|e| anyhow!("{e:?}"))?;
        load(&mut vm, "publisher", PUBLISHER)?;
        let mut program = |name| load(&mut vm, name, Keypair::new().pubkey());
        Ok(Self {
            gate: program("feed")?,
            core: program("percolator")?,
            oracle: program("oracle_adapter")?,
            book: program("limit_book")?,
            amm: program("propamm")?,
            vm,
            payer,
            writer: Keypair::new(),
            output: Rc::new(Keypair::new()),
            mint: SYS,
            dex: SYS,
            market: SYS,
            adapter: SYS,
            vault: SYS,
            auth: SYS,
            users: vec![],
            ctx: [SYS; 2],
            mark: 0,
            at: 0,
            position: None,
            target: 0,
        })
    }
    fn read(&self, k: Key, i: usize) -> Result<u64> {
        let data = self.vm.get_account(&k).context("missing account")?.data;
        Ok(u64::from_le_bytes(
            data.get(i..i + 8).context("short account")?.try_into()?,
        ))
    }
    fn create(&self, k: Key, size: u64, id: Key) -> Ix {
        create_account(
            &self.payer.pubkey(),
            &k,
            self.vm.minimum_balance_for_rent_exemption(size as usize),
            size,
            &id,
        )
    }
    fn submit(&mut self, tx: Transaction) -> Result<()> {
        ensure!(
            bincode::serialized_size(&tx)? <= 1232,
            "oversized transaction"
        );
        let result = self
            .vm
            .send_transaction(tx)
            .map_err(|e| anyhow!("{:?} {:?}", e.err, e.meta.logs))?;
        ensure!(result.compute_units_consumed <= 600000, "compute budget");
        Ok(())
    }
    fn send(&mut self, ixs: &[Ix], keys: &[&Keypair]) -> Result<()> {
        self.vm.expire_blockhash();
        let mut tx = Transaction::new_with_payer(ixs, Some(&self.payer.pubkey()));
        let hash = self.vm.latest_blockhash();
        tx.try_partial_sign(&[&self.payer], hash)?;
        tx.try_partial_sign(keys, hash)?;
        tx.verify()?;
        self.submit(tx)
    }
    pub fn observe(
        &mut self,
        p: Report,
        reference: Report,
        now: u64,
        verifier: Key,
        sign: impl FnOnce(&mut Transaction) -> Result<()>,
    ) -> Result<u64> {
        fresh(p.at, p.oldest, now)?;
        fresh(reference.at, reference.oldest, now)?;
        let first = self.at == 0;
        let slot = now / 400;
        self.vm.warp_to_slot(slot);
        let mut clock = self.vm.get_sysvar::<Clock>();
        clock.unix_timestamp = (now / 1000).try_into()?;
        self.vm.set_sysvar(&clock);
        let f = self.writer.pubkey();
        let g = self.output.pubkey();
        let mut ops = vec![];
        if first {
            ops.push(self.create(f, 80, PUBLISHER));
        }
        ops.push(write(f, verifier, p, reference));
        self.vm.expire_blockhash();
        let mut tx = Transaction::new_with_payer(&ops, Some(&self.payer.pubkey()));
        tx.try_partial_sign(&[&self.payer, &self.writer], self.vm.latest_blockhash())?;
        sign(&mut tx)?;
        tx.verify()?;
        self.submit(tx)?;
        ensure!(
            self.read(f, 72)? == reference.score
                && self.read(f, 8)? == p.score
                && self.read(f, 24)? == p.at.min(reference.at) / 400,
            "publisher mismatch"
        );
        let relay = ix(
            self.gate,
            vec![if first { ws(g) } else { w(g) }, r(f), r(CLOCK)],
            &[],
            &[],
        );
        let mut ops = vec![];
        if first {
            self.send(
                &[self.create(g, 64, self.gate), relay],
                &[&Rc::clone(&self.output)],
            )?;
            self.init()?;
            self.vm.warp_to_slot(slot + 1);
        } else {
            ops.push(relay);
        }
        ops.push(ix(self.oracle, vec![w(self.adapter), r(g)], &[2, 0], &[]));
        ops.push(ix(
            self.oracle,
            vec![r(self.adapter), w(self.market), r(self.auth), r(self.core)],
            &[1],
            &[],
        ));
        self.send(&ops, &[])?;
        ensure!(
            self.read(self.adapter, 336)? == p.score && self.read(g, 24)? == self.read(f, 24)?,
            "relay mismatch"
        );
        self.target = p.score;
        self.mark = self.read(self.market, 280)?;
        self.at = p.oldest.min(reference.oldest);
        Ok(self.mark)
    }
    fn init(&mut self) -> Result<()> {
        let [mint, dex, mkt, adapter] = std::array::from_fn(|_| Keypair::new());
        let [m, d, x, c] = [&mint, &dex, &mkt, &adapter].map(|k| k.pubkey());
        self.mint = m;
        self.dex = d;
        self.market = x;
        self.adapter = c;
        self.vault = Key::find_program_address(&[b"dvlt", d.as_ref()], &self.core).0;
        self.auth = Key::find_program_address(&[b"orac", c.as_ref()], &self.oracle).0;
        let admin = self.payer.pubkey();
        let mut mint_ix = ix(TOKEN, vec![w(m)], &[20, 6], &[]);
        mint_ix.data.extend(admin.to_bytes());
        mint_ix.data.push(0);
        self.send(&[self.create(m, 82, TOKEN), mint_ix], &[&mint])?;
        self.send(
            &[
                self.create(d, 80, self.core),
                ix(
                    self.core,
                    vec![ws(d), ws(admin), r(m), w(self.vault), r(TOKEN), r(SYS)],
                    &[0, 0],
                    &[],
                ),
            ],
            &[&dex],
        )?;
        let mut init = ix(
            self.core,
            vec![w(d), ws(x), r(m), r(self.auth)],
            &[2],
            &[1000, 500, 100, 0, 75, 5 * U, 300, 1, 0, 5000],
        );
        init.data.extend(admin.to_bytes());
        init.data.extend([0; 64]);
        init.data.extend(admin.to_bytes());
        self.send(&[self.create(x, 456, self.core), init], &[&mkt])?;
        let mut config = ix(
            self.oracle,
            vec![
                ws(c),
                r(self.auth),
                r(self.core),
                r(x),
                r(self.output.pubkey()),
            ],
            &[0; 4],
            &[300, 100],
        );
        config.data.extend([0; 81]);
        self.send(&[self.create(c, 464, self.oracle), config], &[&adapter])
    }
}
#[derive(Copy, Clone)]
struct Position {
    buy: bool,
    entry: u64,
    book: u64,
    amm: u64,
}
impl Position {
    fn spread(self, price: u64) -> u64 {
        price * (10 + 2 * self.amm) / 10000
    }
    fn lots(self) -> u64 {
        self.amm + self.book
    }
}
impl Market {
    fn funds(&mut self, i: usize, op: u8, n: u64) -> Result<()> {
        let u = &self.users[i];
        let ins = ix(
            self.core,
            vec![
                r(self.dex),
                w(u.p),
                s(u.owner.pubkey()),
                w(u.t),
                r(self.mint),
                w(self.vault),
                r(TOKEN),
            ],
            &[op],
            &[n],
        );
        self.send(&[ins], &[&Rc::clone(&u.owner)])
    }
    fn wallet(&mut self, n: u64) -> Result<()> {
        let owner = Keypair::new();
        let portfolio = Keypair::new();
        let p = portfolio.pubkey();
        let o = owner.pubkey();
        let m = self.mint;
        let t = Key::find_program_address(&[o.as_ref(), TOKEN.as_ref(), m.as_ref()], &ATA).0;
        self.send(
            &[
                self.create(p, 904, self.core),
                ix(self.core, vec![r(self.dex), ws(p), s(o)], &[5], &[]),
            ],
            &[&portfolio, &owner],
        )?;
        let admin = self.payer.pubkey();
        self.send(
            &[
                ix(
                    ATA,
                    vec![ws(admin), w(t), r(o), r(m), r(SYS), r(TOKEN)],
                    &[1],
                    &[],
                ),
                ix(TOKEN, vec![w(m), w(t), s(admin)], &[7], &[n]),
            ],
            &[],
        )?;
        self.users.push(User {
            owner: Rc::new(owner),
            p,
            t,
        });
        if n > 0 {
            self.funds(self.users.len() - 1, 6, n)?;
        }
        ensure!(
            self.read(p, 104)? == n && self.read(t, 64)? == 0,
            "deposit mismatch"
        );
        Ok(())
    }
    fn bind(&mut self, i: usize) -> Result<()> {
        let k = Keypair::new();
        let ctx = k.pubkey();
        let u = &self.users[i + 1];
        let p = u.p;
        let key = Rc::clone(&u.owner);
        let o = key.pubkey();
        let (program, size, init) = if i == 0 {
            (
                self.book,
                896,
                ix(
                    self.book,
                    vec![ws(ctx), s(o), r(self.core), r(self.dex)],
                    &[0],
                    &[],
                ),
            )
        } else {
            let mut data = [0; 404];
            data[2] = 1;
            for (off, n) in [
                (4, 10),
                (12, 2),
                (20, 3 * U),
                (28, self.read(self.market, 8)?),
                (92, 300),
                (100, 100),
            ] {
                data[off..off + 8].copy_from_slice(&n.to_le_bytes());
            }
            data[116..148].copy_from_slice(self.oracle.as_ref());
            data[148..180].copy_from_slice(self.adapter.as_ref());
            (self.amm, 776, ix(self.amm, vec![ws(ctx), s(o)], &data, &[]))
        };
        self.send(&[self.create(ctx, size, program), init], &[&k, &key])?;
        self.send(
            &[ix(self.core, vec![w(p), s(o), r(ctx)], &[22], &[])],
            &[&key],
        )?;
        self.ctx[i] = ctx;
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        for _ in 0..2 {
            for i in 0..self.users.len() {
                let p = self.users[i].p;
                if self.vm.get_account(&p).context("missing portfolio")?.data[136] != 0 {
                    self.send(
                        &[ix(
                            self.core,
                            vec![r(self.dex), w(p), w(self.market)],
                            &[10],
                            &[],
                        )],
                        &[],
                    )?;
                }
            }
        }
        self.check()
    }
    fn check(&self) -> Result<()> {
        let mut sum = 0u128;
        for u in &self.users {
            for off in [104, 112] {
                sum += u128::from(self.read(u.p, off)?);
            }
        }
        for off in [360, 368, 392, 400] {
            sum += u128::from(self.read(self.market, off)?);
        }
        ensure!(sum == u128::from(self.vault()?), "vault mismatch");
        Ok(())
    }
    pub fn vault(&self) -> Result<u64> {
        self.read(self.vault, 64)
    }
    fn route(
        &mut self,
        pos: Position,
        reduce: bool,
        now: u64,
        price_limit: Option<u64>,
    ) -> Result<()> {
        fresh(self.at, self.at, now)?;
        ensure!(self.mark == self.target, "mark catching up");
        let buy = pos.buy != reduce;
        let mark = self.mark;
        let mut ops = vec![ix(
            Key::from_str_const("ComputeBudget111111111111111111111111111111"),
            vec![],
            &[2, 192, 39, 9, 0],
            &[],
        )];
        let maker = &self.users[1].owner;
        if pos.book > 0 {
            self.send(
                &[ix(
                    self.book,
                    vec![w(self.ctx[0]), s(maker.pubkey())],
                    &[1, 0, 0, u8::from(!buy), 0, 255],
                    &[self.read(self.market, 8)?, mark, 0, pos.book * U, 0, 0],
                )],
                &[&Rc::clone(maker)],
            )?;
        }
        let taker = &self.users[0];
        let price = if buy {
            mark + pos.spread(mark)
        } else {
            mark - pos.spread(mark)
        };
        let routes = [(self.book, pos.book, mark), (self.amm, pos.amm, price)];
        for (i, (prog, n, limit)) in routes.into_iter().enumerate() {
            if n == 0 {
                continue;
            }
            if i == 1 {
                ops.push(ix(
                    prog,
                    vec![w(self.ctx[i]), r(self.adapter)],
                    &[3, 0],
                    &[],
                ));
            }
            ops.push(ix(
                self.core,
                vec![
                    r(self.dex),
                    w(taker.p),
                    s(taker.owner.pubkey()),
                    w(self.users[i + 1].p),
                    r(prog),
                    w(self.ctx[i]),
                    r(IXS),
                    w(self.market),
                ],
                &[23, reduce as u8, buy as u8],
                &[n * U, price_limit.unwrap_or(limit)],
            ));
        }
        if let Err(err) = self.send(&ops, &[&Rc::clone(&taker.owner)]) {
            if pos.book > 0 {
                let owner = Rc::clone(&self.users[1].owner);
                self.send(
                    &[ix(
                        self.book,
                        vec![w(self.ctx[0]), s(owner.pubkey())],
                        &[4],
                        &[],
                    )],
                    &[&owner],
                )?;
            }
            return Err(err);
        }
        for (i, (_, n, price)) in routes.into_iter().enumerate() {
            if n > 0 {
                ensure!(
                    self.read(self.ctx[i], 16)? == price && self.read(self.ctx[i], 24)? == n * U,
                    "fill mismatch"
                );
            }
        }
        let wanted = if reduce { 0 } else { pos.lots() * U };
        for off in [320, 328] {
            ensure!(
                self.read(self.market, off)? == wanted,
                "open interest mismatch"
            );
        }
        self.check()
    }
    pub fn open(&mut self, buy: bool, lots: u64, book: u64, now: u64) -> Result<()> {
        ensure!(
            self.users.is_empty()
                && self.mark > 0
                && self.mark == self.target
                && lots > 0
                && book <= 1
                && lots <= book + 3
                && lots * self.mark <= 1000 * U,
            "invalid order"
        );
        fresh(self.at, self.at, now)?;
        let pos = Position {
            buy,
            entry: self.mark,
            book,
            amm: lots - book,
        };
        self.wallet(lots * self.mark)?;
        self.wallet(book * self.mark)?;
        self.wallet(if pos.amm > 0 { 300 * U } else { 0 })?;
        self.bind(0)?;
        self.bind(1)?;
        self.route(pos, false, now, None)?;
        self.position = Some(pos);
        Ok(())
    }
    pub fn close(&mut self, now: u64, expired: bool) -> Result<[u64; 3]> {
        let pos = self.position.context("no open position")?;
        let x = self.market;
        if expired {
            ensure!(
                now / 400 > self.vm.get_sysvar::<Clock>().slot + 300,
                "source active"
            );
            self.vm.warp_to_slot(now / 400);
            self.refresh()?;
            self.send(&[ix(self.core, vec![w(x)], &[14], &[])], &[])?;
            let accounts: Vec<_> = self.users.iter().map(|u| u.p).collect();
            for &p in &accounts {
                self.send(&[ix(self.core, vec![w(x), w(p)], &[13], &[])], &[])?;
            }
            self.send(&[ix(self.core, vec![w(x)], &[16], &[])], &[])?;
            for p in accounts {
                if self.vm.get_account(&p).context("missing portfolio")?.data[136] != 0 {
                    self.send(&[ix(self.core, vec![w(x), w(p)], &[17, 0], &[])], &[])?;
                }
            }
        } else {
            fresh(self.at, self.at, now)?;
            ensure!(self.mark == self.target, "mark catching up");
            self.refresh()?;
            self.route(pos, true, now, None)?;
            self.refresh()?;
        }
        self.check()?;
        ensure!(
            self.read(x, 320)? == 0 && self.read(x, 328)? == 0,
            "open interest"
        );
        let total = self.vault()?;
        let mut paid = [0; 3];
        for (i, n) in paid.iter_mut().enumerate() {
            *n = self.read(self.users[i].p, 104)?;
            if *n > 0 {
                self.funds(i, 7, *n)?;
            }
            ensure!(
                self.read(self.users[i].p, 104)? == 0 && self.read(self.users[i].t, 64)? == *n,
                "withdrawal mismatch"
            );
        }
        ensure!(
            paid.iter().sum::<u64>() == total && self.vault()? == 0,
            "funds remaining"
        );
        let delta = (self.mark as i128 - pos.entry as i128) * if pos.buy { 1 } else { -1 };
        let spread =
            (pos.spread(pos.entry) + if expired { 0 } else { pos.spread(self.mark) }) as i128;
        ensure!(
            paid.map(i128::from)
                == [
                    (pos.entry as i128 + delta) * pos.lots() as i128 - spread * pos.amm as i128,
                    (pos.entry as i128 - delta) * pos.book as i128,
                    if pos.amm == 0 {
                        0
                    } else {
                        300_000_000 + (spread - delta) * pos.amm as i128
                    }
                ],
            "payout mismatch"
        );
        self.check()?;
        self.position = None;
        Ok(paid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publish::Authority;
    const T: u64 = 1_800_000_000_000;
    fn report(at: u64) -> Report {
        Report {
            at,
            oldest: at,
            score: 100 * U,
            profit: 0,
            capital: 25_000 * U,
            quotes: [0; 6],
        }
    }
    fn opened() -> Result<(Market, Authority)> {
        let mut m = Market::new()?;
        let mut signer = Authority::default();
        let p = report(T);
        m.observe(p, p, T, signer.address(), |tx| signer.sign(tx, p, p, T))?;
        Ok((m, signer))
    }
    #[test]
    fn mixed_order_failure_cancels_and_reuses_margin() -> Result<()> {
        let (mut m, _) = opened()?;
        let pos = Position {
            buy: true,
            entry: m.mark,
            book: 1,
            amm: 1,
        };
        for margin in [200 * U, 100 * U, 300 * U] {
            m.wallet(margin)?;
        }
        m.bind(0)?;
        m.bind(1)?;
        let error = m.route(pos, false, T, Some(m.mark)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("InstructionError(3, InvalidArgument)"),
            "{error}"
        );
        assert_eq!(m.vault()?, 600 * U);
        assert_eq!(m.vm.get_account(&m.ctx[0]).unwrap().data[256], 0);
        for off in [320, 328] {
            assert_eq!(m.read(m.market, off)?, 0);
        }
        m.route(pos, false, T, None)?;
        m.position = Some(pos);
        m.close(T, false)?;
        assert_eq!(m.vault()?, 0);
        Ok(())
    }

    #[test]
    fn partial_fills_cancel_and_reduce() -> Result<()> {
        for buy in [true, false] {
            let (mut m, _) = opened()?;
            let margin = m.mark * 3;
            m.wallet(margin)?;
            m.wallet(margin)?;
            m.bind(0)?;
            let ctx = m.ctx[0];
            let maker = Rc::clone(&m.users[1].owner);
            let taker = Rc::clone(&m.users[0].owner);
            let maker_keys = vec![w(ctx), s(maker.pubkey())];
            let id = m.read(m.market, 8)?;
            let mark = m.mark;
            let book = m.book;
            let rest = |side: bool, n: u64| {
                ix(
                    book,
                    maker_keys.clone(),
                    &[1, 0, 0, side.into(), 0, 255],
                    &[id, mark, 0, n * U, 0, 0],
                )
            };
            let accounts = vec![
                r(m.dex),
                w(m.users[0].p),
                s(taker.pubkey()),
                w(m.users[1].p),
                r(book),
                w(ctx),
                r(IXS),
                w(m.market),
            ];
            let core = m.core;
            let fill = |reduce: bool, n: u64| {
                ix(
                    core,
                    accounts.clone(),
                    &[23, reduce.into(), (buy != reduce).into()],
                    &[n * U, mark],
                )
            };
            m.send(&[rest(!buy, 3)], &[&maker])?;
            for n in 1..=2 {
                m.send(&[fill(false, 1)], &[&taker])?;
                assert_eq!(m.read(ctx, 16)?, mark);
                assert_eq!(m.read(ctx, 24)?, U);
                assert_eq!(m.read(ctx, 288)?, (3 - n) * U);
                for off in [320, 328] {
                    assert_eq!(m.read(m.market, off)?, n * U);
                }
                m.check()?;
            }
            m.send(&[ix(book, maker_keys.clone(), &[4], &[])], &[&maker])?;
            assert_eq!(m.vm.get_account(&ctx).unwrap().data[256], 0);
            m.send(&[rest(buy, 2)], &[&maker])?;
            m.send(&[fill(true, 2)], &[&taker])?;
            m.refresh()?;
            for i in 0..2 {
                assert_eq!(m.read(m.users[i].p, 104)?, margin);
                m.funds(i, 7, margin)?;
            }
            assert_eq!(m.vault()?, 0);
        }
        Ok(())
    }
    #[test]
    fn controlled_liquidation_then_wind_down() -> Result<()> {
        let (mut m, mut a) = opened()?;
        m.open(false, 1, 1, T)?;
        let x = m.market;
        let taker = m.users[0].p;
        let maker = m.users[1].p;
        let liq = ix(m.core, vec![r(m.dex), w(taker), w(x)], &[12], &[]);
        let initial = m.vault()?;
        let check = |e: anyhow::Error| assert!(e.to_string().contains("Custom(116)"), "{e}");
        check(m.send(std::slice::from_ref(&liq), &[]).unwrap_err());
        assert_eq!(m.vault()?, initial);
        for i in 1..=145 {
            let t = T + i * 4000;
            let p = Report {
                score: 100 * U + 700000 * i,
                profit: 175000000,
                ..report(t)
            };
            m.observe(p, p, t, a.address(), |tx| a.sign(tx, p, p, t))?;
            match m.send(std::slice::from_ref(&liq), &[]) {
                Ok(()) => break,
                Err(e) => check(e),
            }
        }
        assert_eq!(m.vm.get_account(&taker).unwrap().data[136], 0);
        assert_eq!(m.read(x, 320)?, U);
        assert_eq!(m.read(x, 328)?, 0);
        m.check()?;
        m.vm.warp_to_slot(m.vm.get_sysvar::<Clock>().slot + 301);
        m.refresh()?;
        m.send(&[ix(m.core, vec![w(x), w(maker)], &[13], &[])], &[])?;
        m.send(&[ix(m.core, vec![w(x)], &[16], &[])], &[])?;
        if m.vm.get_account(&maker).unwrap().data[136] != 0 {
            m.send(&[ix(m.core, vec![w(x), w(maker)], &[17, 0], &[])], &[])?;
        }
        m.check()?;
        assert_eq!(m.read(maker, 104)?, initial);
        m.funds(1, 7, initial)?;
        assert_eq!(m.vault()?, 0);
        Ok(())
    }

    #[test]
    fn relay_rejects_replay_and_bad_accounts() -> Result<()> {
        let (mut m, _) = opened()?;
        let g = m.output.pubkey();
        let f = m.writer.pubkey();
        let before = m.vm.get_account(&g).unwrap();
        for (accounts, code) in [
            (vec![w(g), r(f), r(CLOCK)], "Custom(300)"),
            (vec![r(g), r(f), r(CLOCK)], "InvalidAccountData"),
            (vec![w(g), r(f), r(m.payer.pubkey())], "Custom(304)"),
            (vec![w(g), r(g), r(CLOCK)], "InvalidAccountData"),
            (vec![w(m.market), r(f), r(CLOCK)], "IllegalOwner"),
        ] {
            let e = m.send(&[ix(m.gate, accounts, &[], &[])], &[]).unwrap_err();
            assert!(e.to_string().contains(code), "{e}");
            assert_eq!(m.vm.get_account(&g).unwrap(), before);
        }
        Ok(())
    }
    #[test]
    fn publisher_rejects_invalid_openings_and_stale_updates() -> Result<()> {
        let mut m = Market::new()?;
        let v = Keypair::new();
        let writer = Keypair::new();
        let f = writer.pubkey();
        m.send(&[m.create(f, 80, PUBLISHER)], &[&writer])?;
        m.vm.warp_to_slot(T / 400);
        let p = report(T);
        let before = m.vm.get_account(&f).unwrap();
        for (n, code) in [
            (0, "MissingRequiredSignature"),
            (1, "InvalidAccountData"),
            (2, "Custom(306)"),
            (3, "Custom(300)"),
            (4, "Custom(305)"),
            (5, "InvalidInstructionData"),
            (6, "Custom(306)"),
        ] {
            let mut ins = write(f, v.pubkey(), p, p);
            match n {
                0 => ins.accounts[2].is_signer = false,
                1 => ins.accounts[0].is_writable = false,
                2 => ins.data[0] += 1,
                3 => ins.data[24..32].copy_from_slice(&(T / 400 - 75).to_le_bytes()),
                4 => ins.data[40] = 1,
                5 => ins.data.truncate(100),
                _ => ins.data[88..96].copy_from_slice(&u64::MAX.to_le_bytes()),
            }
            let mut keys = vec![&writer];
            if n != 0 {
                keys.push(&v);
            }
            let e = m.send(&[ins], &keys).unwrap_err();
            assert!(e.to_string().contains(code), "{e}");
            assert_eq!(m.vm.get_account(&f).unwrap(), before);
        }
        m.send(&[write(f, v.pubkey(), p, p)], &[&writer, &v])?;
        let after = m.vm.get_account(&f).unwrap();
        assert_eq!(before.lamports, after.lamports);
        assert_eq!(after.owner, PUBLISHER);
        assert_eq!(m.read(f, 8)?, 100 * U);
        Ok(())
    }
}
