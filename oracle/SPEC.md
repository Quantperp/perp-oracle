# Local publisher and relay

These are local program identities. There is no deployment instruction.

## Publisher.write

Provide three distinct accounts in order. The 80-byte publisher-owned source must sign and be writable. Clock is the canonical 40-byte sysvar. The verifier signs read-only. Create the rent-exempt source atomically with its first write. There is no PDA, bump, CPI, transfer or close in the publisher. Choose fresh keys for each wallet set and round.

The 112-byte instruction is fourteen little-endian UInt64 words.

| Offset | Field | Rule |
| --- | --- | --- |
| 0 | Proposed score E6 | 1 through 10^12 |
| 8 | Observation slot | Strictly newer, no later than Clock |
| 16 | Reference score E6 | Same range, at most 10,000 units from proposed |
| 24 | Oldest input slot | Positive, no later than observation, age under 75 slots |
| 32 | Mode | 1 for portfolios containing Solana, 2 for venue-only |
| 40, 48 | SOL pair | Mark and Coinbase, within 0.5% |
| 56, 64 | USELESS pair | Two five-minute pool averages within 2% |
| 72, 80 | STONK pair | Two five-minute pool averages within 2% |
| 88 | Absolute reference profit in microdollars | Must produce a rounded step of at most 25 points |
| 96 | Usual capital in microdollars | 25,000 through 10 billion dollars |
| 104 | Loss flag | 0 or 1 |

Mode 1 pairs use the lower price as denominator. Each value must be positive and at most 10^15. Mode 2 requires six zeros. The first write requires both scores to equal 100,000,000 (100 points), zero profit and a zero loss flag. An invalid opening returns 306 after the range and disagreement checks. Each later reference must exactly equal the stored reference plus or minus the rounded step. Compute the unsigned step as floor((absolute profit × 100,000,000 + floor(capital / 2)) / capital). Reject profit above capital before scaling. Divide in stages of 1,000, 1,000 and 100, carrying the remainder and rounding only at the end. Each scaled intermediate is at most 10^19, below UInt64.max. Rounding halves goes away from zero. Reject steps above 25 points.

Store FEED, proposed score, zero confidence and observation slot at offsets 0, 8, 16 and 24. Pin verifier at 32, mode at 64 and store the updated reference at 72. The program trusts the initial verifier selection and the signed inputs. Wallet and round identity are client checks.

Wrong count or length returns InvalidInstructionData, wrong owner IllegalOwner, absent signature MissingRequiredSignature and duplicate accounts or wrong mutability InvalidAccountData. Error 300 covers time and score range, 302 covers Clock or a changed verifier or mode, 304 covers account length, 305 covers quote or score disagreement and 306 covers arithmetic and input limits. A rejection rolls back all account writes.

## Feed.publish

- Empty data. Exactly three distinct accounts. A writable program-owned 64-byte output, signing only on the first write, a publisher-owned 80-byte source, and canonical Clock. Source and Clock need only read access. No PDA, bump, transfers, CPI or close. Allocate the rent-exempt output on first publish. First write binds the source at offset 32. Subsequent relayers need no source or output signature.
- Copy the four words without restamping. Require a positive score up to 10^12 and a newer observation slot no later than Clock and at most 300 slots old, require the FEED tag and zero reserved field. Errors follow the publisher except that source identity or source owner mismatch returns 302 and malformed tag or reserved field returns 304. Failure is atomic.

## Market

Only existing Percolator instructions are used. The client pins the feed account and owner, uses the adapter's orac PDA and Core's dvlt PDA with canonical bumps and the adapter and DEX public keys respectively. No network writes. Relayed readings keep their source slot. Freshness in milliseconds is an additional off-chain check. The runner creates separate markets and signing keys per portfolio, side and run. Zero scores require final settlement outside this positive-price relay. No invented terminal price.

## Local timing and settlement

A source update and its relay each require a newer observation slot. The pinned adapter permits rereading a record in the same slot. Its stored publication time and Core mark stay unchanged. See upstream Percolator/Oracle/Impl/AdapterRecord.lean, recordWords. The client checks the oldest input separately at order time and will not trade a stale observation. For an expired market, the expiry path checks elapsed VM slots, invokes Core wind-down, clears each portfolio, resolves claims and withdraws to the local token accounts. The normal close path uses opposite orders and includes the exit spread. These paths have different economics. Neither invents a terminal price.


## Rust verifier

A separate process keeps a temporary signer per portfolio and direction. The verifier reads its own inputs and reconstructs the expected transaction. It checks payer and source signatures, account flags, price pairs, score, instruction list, freshness and slot progression before signing. First use binds the source key. Later writes must use that same key. The first transaction creates the 80-byte source with exactly the rent required by the local VM.

The verifier reads requests and returns responses over private process pipes. Failed checks terminate the session. Both processes run under the same machine owner. No network transaction is submitted.
