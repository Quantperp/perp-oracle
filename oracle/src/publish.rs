use crate::score::{Report, START, fresh, prices};
use anyhow::{Result, ensure};
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_system_interface::instruction::create_account;
use solana_transaction::Transaction;

pub const PUBLISHER: Address =
    Address::from_str_const("8Pj2FhM81B79qrDxGcnTkXzKb1JVW6uMehQB1wNurWge");
pub const CLOCK: Address = Address::from_str_const("SysvarC1ock11111111111111111111111111111111");

pub fn write(source: Address, verifier: Address, proposal: Report, r: Report) -> Instruction {
    let q = r.quotes;
    let p = proposal.quotes;
    let words = [
        proposal.score,
        proposal.at.min(r.at) / 400,
        r.score,
        proposal.oldest.min(r.oldest) / 400,
        if q == [0; 6] { 2 } else { 1 },
        p[0],
        q[1],
        p[2],
        q[3],
        p[4],
        q[5],
        r.profit.unsigned_abs(),
        r.capital,
        u64::from(r.profit < 0),
    ];
    Instruction {
        program_id: PUBLISHER,
        accounts: vec![
            AccountMeta::new(source, true),
            AccountMeta::new_readonly(CLOCK, false),
            AccountMeta::new_readonly(verifier, true),
        ],
        data: words.into_iter().flat_map(u64::to_le_bytes).collect(),
    }
}

pub struct Authority {
    key: Keypair,
    bound: Option<Address>,
    slot: u64,
}
impl Default for Authority {
    fn default() -> Self {
        Self {
            key: Keypair::new(),
            bound: None,
            slot: 0,
        }
    }
}
impl Authority {
    pub fn address(&self) -> Address {
        self.key.pubkey()
    }
    pub fn sign(
        &mut self,
        tx: &mut Transaction,
        proposal: Report,
        r: Report,
        now: u64,
    ) -> Result<()> {
        fresh(r.at, r.oldest, now)?;
        fresh(proposal.at, proposal.oldest, now)?;
        let slot = proposal.at.min(r.at) / 400;
        ensure!(
            slot > self.slot
                && r.at / 400 - slot <= 15
                && now / 400 - proposal.oldest.min(r.oldest) / 400 < 75,
            "stale or replayed slot"
        );
        ensure!(
            proposal.score.abs_diff(r.score) <= 10000,
            "score disagreement"
        );
        ensure!(
            (proposal.quotes == [0; 6]) == (r.quotes == [0; 6]),
            "mode mismatch"
        );
        prices([
            proposal.quotes[0],
            r.quotes[1],
            proposal.quotes[2],
            r.quotes[3],
            proposal.quotes[4],
            r.quotes[5],
        ])?;
        let keys = &tx.message.account_keys;
        ensure!(
            keys.len() >= 3 && tx.signatures.len() == 3,
            "wrong signer count"
        );
        let (payer, source) = (keys[0], keys[1]);
        ensure!(
            payer != source && payer != self.address() && source != self.address(),
            "duplicate signer"
        );
        let mut ixs = vec![];
        if let Some(k) = self.bound {
            ensure!(source == k, "source changed")
        } else {
            ensure!(
                proposal.score == START && r.score == START && r.profit == 0,
                "invalid opening"
            );
            // LiteSVM's default rent for an 80-byte source.
            static RENT: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
                litesvm::LiteSVM::new().minimum_balance_for_rent_exemption(80)
            });
            ixs.push(create_account(&payer, &source, *RENT, 80, &PUBLISHER));
        }
        ixs.push(write(source, self.address(), proposal, r));
        let mut expected = Transaction::new_with_payer(&ixs, Some(&payer));
        expected.message.recent_blockhash = tx.message.recent_blockhash;
        ensure!(
            expected.message == tx.message,
            "unexpected instruction or account"
        );
        ensure!(
            tx.verify_with_results() == [true, true, false],
            "invalid partial signatures"
        );
        tx.try_partial_sign(&[&self.key], tx.message.recent_blockhash)?;
        tx.verify()?;
        self.slot = slot;
        self.bound = Some(source);
        Ok(())
    }
}
