import Feed

open LeanSVM
set_option autoImplicit false
namespace Quantperp.Publisher

@[inline] def near (a b scale : UInt64) : Bool :=
  let lo := if a < b then a else b
  let hi := if a < b then b else a
  lo > 0 && hi <= 1000000000000000 && (hi - lo) * scale <= lo

-- Scale by 10^8 in stages. Each remainder is below capital (at most 10^16).
@[inline] def roundedStep (profit capital : UInt64) : UInt64 :=
  let a := profit * (1000 : UInt64)
  let b := (a % capital) * (1000 : UInt64)
  let c := (b % capital) * (100 : UInt64)
  (a / capital) * (100000 : UInt64) + (b / capital) * (100 : UInt64) + (c + (capital >>> (1 : UInt64))) / capital

/-- The source and verifier sign each observation. Later relays need no signer. -/
def write (input : Ptr) : SolanaM Unit := do
  SolanaM.require ((← Input.numAccounts input) == 3) Err.invalidInstructionData
  let (src, clock, verifier, ix, pid) ← Input.parseStrict3 input
  SolanaM.require (ix.len == 112) Err.invalidInstructionData
  SolanaM.require (← AccountView.isSigner src) Err.missingRequiredSignature
  SolanaM.require (← AccountView.isWritable src) Err.invalidAccountData
  SolanaM.require (← pubkeyEq (AccountView.ownerPtr src) pid) Err.illegalOwner
  SolanaM.require ((← AccountView.dataLen src) == 80) 304
  SolanaM.require ((← AccountView.dataLen clock) == 40) 304
  SolanaM.require (← Feed.keyWords (AccountView.keyPtr clock)
    14516446405214971654 13140973102079104552 6660062555789614731 559633779) 302
  SolanaM.require (← AccountView.isSigner verifier) Err.missingRequiredSignature
  SolanaM.require (!(← AccountView.isWritable verifier)) Err.invalidAccountData
  let score ← loadU64 ix.ptr 0
  let slot ← loadU64 ix.ptr 8
  let last ← AccountView.readDataU64 src 24
  let now ← AccountView.readDataU64 clock 0
  SolanaM.require (Feed.valid score slot now last) 300
  let ref ← loadU64 ix.ptr 16
  let oldest ← loadU64 ix.ptr 24
  let mode ← loadU64 ix.ptr 32
  SolanaM.require (oldest > 0 && oldest <= slot && now - oldest < 75 && ref > 0 && ref <= 1000000000000) 300
  SolanaM.require (score <= ref + 10000 && ref <= score + 10000) 305
  let sol ← loadU64 ix.ptr 40
  let usd ← loadU64 ix.ptr 48
  let a ← loadU64 ix.ptr 56
  let b ← loadU64 ix.ptr 64
  let c ← loadU64 ix.ptr 72
  let d ← loadU64 ix.ptr 80
  let profit ← loadU64 ix.ptr 88
  let capital ← loadU64 ix.ptr 96
  let loss ← loadU64 ix.ptr 104
  SolanaM.require (profit <= capital && capital >= 25000000000 && capital <= 10000000000000000 && loss <= 1) 306
  let saved := AccountView.dataPtr src + 32
  let key := AccountView.keyPtr verifier
  if last == 0 then
    SolanaM.require (score == 100000000 && ref == 100000000 && profit == 0 && loss == 0) 306
    pubkeyCopy saved key
    AccountView.writeDataU64 src 64 mode
  else
    SolanaM.require (← pubkeyEq saved key) 302
    SolanaM.require ((← AccountView.readDataU64 src 64) == mode) 302
    let previous ← AccountView.readDataU64 src 72
    let step : UInt64 := roundedStep profit capital
    SolanaM.require (step <= 25000000) 306
    if loss == 1 then
      SolanaM.require (ref + step == previous) 306
    else
      SolanaM.require (previous + step == ref) 306
  if mode == 1 then
    SolanaM.require (near sol usd 200 && near a b 50 && near c d 50) 305
  else
    SolanaM.require (mode == 2 && sol == 0 && usd == 0 && a == 0 && b == 0 && c == 0 && d == 0) 305
  AccountView.writeDataU64 src 72 ref
  AccountView.writeDataU64 src 0 0x44454546
  AccountView.writeDataU64 src 8 score
  AccountView.writeDataU64 src 16 0
  AccountView.writeDataU64 src 24 slot

end Quantperp.Publisher
