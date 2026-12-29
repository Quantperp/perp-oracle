import Feed
namespace Quantperp.Feed

theorem bounds {price pub now last : UInt64} (h : valid price pub now last = true) :
    0 < price ∧ price ≤ 1000000000000 ∧ last < pub ∧ pub ≤ now ∧ now - pub ≤ 300 := by
  simp [valid] at h
  exact ⟨h.1.1.1.1, h.1.1.1.2, h.1.1.2, h.1.2, h.2⟩

theorem noRepeat (price pub now : UInt64) : valid price pub now pub = false := by
  simp [valid]

#print axioms bounds
#print axioms noRepeat
end Quantperp.Feed
