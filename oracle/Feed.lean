import LeanSVM.Input
open LeanSVM
set_option autoImplicit false
namespace Quantperp.Feed

@[inline] def keyWords (p : Ptr) (a b c d : UInt64) : SolanaM Bool := do
  return (← loadU64 p 0) == a && (← loadU64 p 8) == b &&
    (← loadU64 p 16) == c && (← loadU64 p 24) == d

@[inline] def valid (price pub now last : UInt64) : Bool :=
  price > 0 && price <= 1000000000000 && pub > last && pub <= now && now - pub <= 300

def publish (input : Ptr) : SolanaM Unit := do
  SolanaM.require ((← Input.numAccounts input) == 3) Err.invalidInstructionData
  let (out, src, clock, ix, pid) ← Input.parseStrict3 input
  SolanaM.require (ix.len == 0) Err.invalidInstructionData
  SolanaM.require (← AccountView.isWritable out) Err.invalidAccountData
  SolanaM.require (← pubkeyEq (AccountView.ownerPtr out) pid) Err.illegalOwner
  SolanaM.require ((← AccountView.dataLen out) == 64) 304
  SolanaM.require ((← AccountView.dataLen src) == 80) 304
  SolanaM.require ((← AccountView.dataLen clock) == 40) 304
  -- Local bridge owner 8Pj2FhM81B79qrDxGcnTkXzKb1JVW6uMehQB1wNurWge, four little-endian words.
  SolanaM.require (← keyWords (AccountView.ownerPtr src)
    6474074314329674861 492537229514735849 9954666627339331202 10893800153050360135) 302
  -- SysvarC1ock11111111111111111111111111111111.
  SolanaM.require (← keyWords (AccountView.keyPtr clock)
    14516446405214971654 13140973102079104552 6660062555789614731 559633779) 302
  SolanaM.require ((← AccountView.readDataU64 src 0) == 0x44454546) 304
  SolanaM.require ((← AccountView.readDataU64 src 16) == 0) 304
  let price ← AccountView.readDataU64 src 8
  let pub ← AccountView.readDataU64 src 24
  let now ← AccountView.readDataU64 clock 0
  let last ← AccountView.readDataU64 out 24
  SolanaM.require (valid price pub now last) 300
  let saved := AccountView.dataPtr out + 32
  let key := AccountView.keyPtr src
  if last == 0 then
    SolanaM.require (← AccountView.isSigner out) Err.missingRequiredSignature
    pubkeyCopy saved key
  else
    SolanaM.require (← pubkeyEq saved key) 302
  AccountView.writeDataU64 out 0 0x44454546
  AccountView.writeDataU64 out 8 price
  AccountView.writeDataU64 out 16 0
  AccountView.writeDataU64 out 24 pub
end Quantperp.Feed
