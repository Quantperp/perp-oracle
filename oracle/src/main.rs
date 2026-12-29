use anyhow::{Context, Result, bail, ensure};
use quantperp_oracle::{
    data::{Reader, now},
    market::Market,
    publish::Authority,
    score::Report,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use solana_address::Address;
use solana_transaction::Transaction;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

#[derive(Serialize, Deserialize)]
enum Request {
    Ready,
    Sample,
    Sign {
        market: String,
        side: usize,
        proposed: Report,
        tx: Box<Transaction>,
    },
}
type Batch = BTreeMap<String, (Report, [Address; 2])>;
fn send(w: &mut impl Write, x: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *w, x)?;
    w.write_all(b"\n")?;
    w.flush()?;
    Ok(())
}
fn receive<T: DeserializeOwned>(r: &mut impl BufRead) -> Result<Option<T>> {
    let mut bytes = vec![];
    if r.take(32768).read_until(b'\n', &mut bytes)? == 0 {
        return Ok(None);
    }
    ensure!(
        bytes.last() == Some(&b'\n'),
        "oversized or incomplete message"
    );
    Ok(Some(serde_json::from_slice(&bytes)?))
}
fn verifier(name: &str) -> Result<()> {
    let mut reader = Reader::new(name, true)?;
    reader.warm()?;
    let mut signers = BTreeMap::<String, [Authority; 2]>::new();
    let mut reports = Batch::new();
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();

    while let Some(req) = receive(&mut input)? {
        match req {
            Request::Ready => send(&mut output, &"ready")?,
            Request::Sample => {
                reports.clear();
                for (name, r) in reader.sample()? {
                    let keys = signers.entry(name.clone()).or_default();
                    reports.insert(name, (r, [keys[0].address(), keys[1].address()]));
                }
                send(&mut output, &reports)?;
            }
            Request::Sign {
                market,
                side,
                proposed,
                mut tx,
            } => {
                let reference = reports.get(&market).context("missing report")?.0;
                let signer = signers
                    .get_mut(&market)
                    .and_then(|s| s.get_mut(side))
                    .context("invalid signer")?;
                signer.sign(&mut tx, proposed, reference, now()?)?;
                send(&mut output, &tx)?;
            }
        }
    }
    Ok(())
}
struct Peer {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.wait();
    }
}
impl Peer {
    fn start(name: &str) -> Result<Self> {
        let mut command = match std::env::var("QP_VERIFIER").as_deref() {
            Ok("docker") => {
                let mut cmd = Command::new("docker");
                cmd.args([
                    "run",
                    "-i",
                    "--rm",
                    "--read-only",
                    "--cap-drop=ALL",
                    "--security-opt=no-new-privileges",
                    "--pids-limit=80",
                    "--memory=512m",
                    "-e",
                    "SOLANA_READ_RPC=https://solana-rpc.publicnode.com",
                    "qp-verifier:rust",
                ]);
                cmd
            }
            Err(std::env::VarError::NotPresent) => Command::new(std::env::current_exe()?),
            _ => bail!("invalid verifier mode"),
        };
        let mut child = command
            .args(["verify", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        Ok(Self {
            input: Some(child.stdin.take().context("missing verifier stdin")?),
            output: BufReader::new(child.stdout.take().context("missing verifier stdout")?),
            child,
        })
    }
    fn sign(&mut self, name: &str, side: usize, p: Report, tx: &mut Transaction) -> Result<()> {
        send(
            self.input.as_mut().context("no pipe")?,
            &Request::Sign {
                market: name.to_owned(),
                side,
                proposed: p,
                tx: Box::new(tx.clone()),
            },
        )?;
        let signed: Transaction = receive(&mut self.output)?.context("signer refused")?;
        ensure!(signed.message == tx.message, "verifier changed message");
        signed.verify()?;
        *tx = signed;
        Ok(())
    }
}
fn run(name: &str, watch: Option<u64>) -> Result<()> {
    let mut reader = Reader::new(name, false)?;
    let mut peer = Peer::start(name)?;
    if !matches!(name, "leo" | "flood" | "doomer") {
        eprintln!("Collecting five minutes of pool prices");
    }
    send(peer.input.as_mut().context("no pipe")?, &Request::Ready)?;
    reader.warm()?;
    ensure!(
        receive::<String>(&mut peer.output)?.as_deref() == Some("ready"),
        "verifier unavailable"
    );
    let mut active = BTreeMap::<String, Vec<Market>>::new();
    let mut closed = std::collections::BTreeSet::new();
    let start = now()?;
    for tick in 1u64.. {
        send(peer.input.as_mut().context("no pipe")?, &Request::Sample)?;
        let rows = reader.sample()?;
        let batch: Batch = receive(&mut peer.output)?.context("verifier stopped")?;
        ensure!(rows.keys().eq(batch.keys()), "feed mismatch");
        for (name, p) in rows {
            if closed.contains(&name) {
                continue;
            }
            let (reference, keys) = batch[&name];
            let markets = active.entry(name.clone()).or_default();
            let first = markets.is_empty();
            if first {
                markets.push(Market::new()?);
                if watch.is_none() {
                    markets.push(Market::new()?);
                }
            }
            let mut mark = 0;
            for (i, m) in markets.iter_mut().enumerate() {
                let result = m
                    .observe(p, reference, now()?, keys[i], |tx| {
                        peer.sign(&name, i, p, tx)
                    })
                    .with_context(|| format!("{name} publish"))?;
                if i == 0 {
                    mark = result
                } else {
                    ensure!(mark == result, "mark disagreement")
                }
                if first && watch.is_none() {
                    m.open(i == 0, 2, 1, now()?)?;
                }
            }
            println!(
                "{name} at {} score {} reference {} mark {mark}",
                p.at, p.score, reference.score
            );
            if watch.is_none() && !first && mark == p.score && mark != 100000000 {
                for (side, m) in markets.iter_mut().enumerate() {
                    m.close(now()?, false)?;
                    println!(
                        "{name} {} exit vault {}",
                        if side == 0 { "long" } else { "short" },
                        m.vault()?
                    );
                }
                closed.insert(name);
            }
        }
        if watch == Some(tick) || closed.len() == batch.len() {
            return Ok(());
        }
        ensure!(
            watch.is_some() || now()? - start < 600000,
            "no complete market move"
        );
        std::thread::sleep(Duration::from_secs(7));
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [op, name] if op == "verify" => verifier(name),
        [name] => run(name, None),
        [name, flag, n] if flag == "--watch" => {
            let count = n.parse()?;
            ensure!(count > 0, "positive count required");
            run(name, Some(count))
        }
        _ => bail!("usage: quantperp-oracle <market|all> [--watch count]"),
    }
}
