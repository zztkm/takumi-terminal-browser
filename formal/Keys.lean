import Std

/- Key-down events after Win32 decoding. A step includes the reply to `begin-text`;
   `ready` is ignored for every other command. Effects stop at the UI boundary:
   `open:` requests URL validation, not necessarily navigation. -/
namespace BrowserKeys

inductive State where
  | normal | address (chars : List Char) | selected (chars : List Char) | editing | stopped
  deriving DecidableEq, Repr

abbrev Result := State × String

def inNormal (vim ready : Bool) (u : Nat) : Result :=
  if u = 12 then (.address [], "draft")
  else if u = 18 then (.normal, "reload")
  else if u = 9 then (.normal, "tab")
  else if u = 13 then (.normal, "follow")
  else if u = 27 then (.normal, "dismiss")
  else if vim then
    match u with
    | 106 => (.normal, "down")
    | 107 => (.normal, "up")
    | 110 => (.normal, "next")
    | 98 => (.normal, "back")
    | 102 => (.normal, "forward")
    | 114 => (.normal, "reload")
    | 118 => (.normal, "redraw")
    | 113 => (.stopped, "quit")
    | 111 => (.address [], "draft")
    | 105 => (if ready then .editing else .normal, "begin-text")
    | _ => (.normal, "ignore")
  else (.normal, "ignore")

def inAddress (xs : List Char) (u n : Nat) : Result :=
  if u = 27 then (.normal, "dismiss")
  else if u = 1 then (if xs.isEmpty then .address [] else .selected xs, "draft")
  else if u = 13 then (.normal, "open:" ++ String.mk xs)
  else if u = 8 ∨ u = 127 then (.address (xs.take (xs.length - n)), "draft")
  else if 33 ≤ u ∧ u ≤ 126 then
    let count := min n (4096 - xs.length)
    (.address (xs ++ List.replicate count (Char.ofNat u)), "draft")
  else (.address xs, "ignore")

-- The WebView owns the value/caret. These are effects, not an emulated text buffer.
def inEditing (u n : Nat) : Result :=
  if u = 12 then (.address [], "blur+draft")
  else if u = 18 then (.editing, "reload")
  else if u = 27 then (.normal, "end-text")
  else if u = 8 ∨ u = 127 then (.editing, s!"key:8:{min n 64}")
  else if u = 9 ∨ u = 13 then (.editing, s!"key:{u}:1")
  else if 32 ≤ u ∧ u ≤ 126 then (.editing, s!"text:{u}:{min n 1024}")
  else (.editing, "ignore")

def step (vim ready : Bool) (s : State) (u n : Nat) : Result :=
  if n = 0 ∨ s = .stopped then (s, "ignore")
  else if u = 3 then (.stopped, "quit")
  else if u = 20 then (s, "tab-new")
  else if u = 23 then (s, "tab-close")
  else match s with
    | .normal => inNormal vim ready u
    | .address xs => inAddress xs u n
    | .selected xs =>
      if u = 8 ∨ u = 127 ∨ (33 ≤ u ∧ u ≤ 126) then inAddress [] u n
      else if u = 13 ∨ u = 27 then inAddress xs u n
      else (s, if u = 1 then "draft" else "ignore")
    | .editing => inEditing u n
    | .stopped => (.stopped, "ignore")

/-- Stronger than just j/q: all printable ASCII is inert outside a draft without --vim. -/
theorem plain_printable (u n : Nat) (ready : Bool) (lo : 32 ≤ u) (_hi : u ≤ 126) :
    step false ready .normal u n = (.normal, "ignore") := by
  have h3 : u ≠ 3 := by omega
  have h9 : u ≠ 9 := by omega
  have h12 : u ≠ 12 := by omega
  have h13 : u ≠ 13 := by omega
  have h18 : u ≠ 18 := by omega
  have h27 : u ≠ 27 := by omega
  have h20 : u ≠ 20 := by omega
  have h23 : u ≠ 23 := by omega
  by_cases h : n = 0 <;> simp [step, inNormal, h, h3, h9, h12, h13, h18, h20, h23, h27]

def runKeys (vim ready : Bool) (s : State) : List (Nat × Nat) → State × List String
  | [] => (s, [])
  | k :: ks =>
    let r := step vim ready s k.1 k.2
    let tail := runKeys vim ready r.1 ks
    (tail.1, r.2 :: tail.2)

/-- No hidden editor entry, scroll, or quit anywhere in a printable input sequence. -/
theorem plain_trace (ready : Bool) (ks : List (Nat × Nat))
    (h : ∀ k ∈ ks, 32 ≤ k.1 ∧ k.1 ≤ 126) :
    runKeys false ready .normal ks = (.normal, ks.map (fun _ => "ignore")) := by
  induction ks with
  | nil => rfl
  | cons k ks ih =>
    have hk := h k (by simp)
    have ht : ∀ x ∈ ks, 32 ≤ x.1 ∧ x.1 ≤ 126 := fun x hx => h x (List.mem_cons_of_mem _ hx)
    simp [runKeys, plain_printable k.1 k.2 ready hk.1 hk.2, ih ht]

/-- A printable q while editing is forwarded as text, never quit. -/
theorem editing_q (vim ready : Bool) (n : Nat) :
    step vim ready .editing 113 (n+1) = (.editing, s!"text:{(113 : Nat)}:{min (n+1) 1024}") := by
  simp [step, inEditing]

/-- Backspace and DEL in the URL draft consume the entire repeat count without underflow. -/
theorem erase_repeat (vim ready : Bool) (xs : List Char) (n u : Nat)
    (key : u = 8 ∨ u = 127) : step vim ready (.address xs) u (n+1) =
      (.address (xs.take (xs.length - (n+1))), "draft") := by
  rcases key with rfl | rfl <;> simp [step, inAddress]

-- Replays the same checked-in observations as Rust's shared_keyboard_traces.
def observation : State → String × Nat
  | .normal => ("normal", 0)
  | .stopped => ("stopped", 0)
  | .editing => ("text", 0)
  | .address xs | .selected xs => ("address", xs.length)

def checkTraces (input : String) : IO Unit := do
  let mut vim := false
  let mut s := State.normal
  let mut lineNo := 0
  for line in input.splitOn "\n" do
    lineNo := lineNo + 1
    let fields := ((line.replace "\r" "").splitOn " ").filter (fun f => !f.isEmpty)
    match fields with
    | [] | "#" :: _ => pure ()
    | ["reset", mode] =>
      unless mode == "plain" || mode == "vim" do throw (IO.userError s!"bad reset on line {lineNo}")
      vim := mode == "vim"
      s := .normal
    | [u, n, ready, effect, phase, len] =>
      let some code := u.toNat? | throw (IO.userError s!"bad unit on line {lineNo}")
      let some count := n.toNat? | throw (IO.userError s!"bad repeat on line {lineNo}")
      unless code ≤ 65535 && count ≤ 65535 && (ready == "0" || ready == "1") do
        throw (IO.userError s!"bad event on line {lineNo}")
      let (next, out) := step vim (ready == "1") s code count
      let (actual, size) := observation next
      unless out.replace " " "%20" == effect && actual == phase && toString size == len do
        throw (IO.userError s!"line {lineNo}: got {out}, {actual}, length {size}")
      s := next
    | _ => throw (IO.userError s!"malformed trace line {lineNo}")

end BrowserKeys

def main (args : List String) : IO Unit := do
  let [path] := args | throw (IO.userError "usage: lean --run Keys.lean key-traces.txt")
  BrowserKeys.checkTraces (← IO.FS.readFile path)
  IO.println "Keyboard traces passed."
