---
name: verify-vocab-merge-protocol
description: "Formally verify ListenFolio's asynchronous vocabulary-card sync and word-merge coordination protocol across src/app.rs, src/app/vocabulary.rs, and src/app/history.rs using an exhaustive explicit-state BFS model checker. Use whenever editing vocabulary persistence, SyncState, word-range merging, or document save guards."
---

# Verify Vocabulary Sync & Word-Merge Protocol

This skill runs an exhaustive explicit-state BFS model checker against ListenFolio's asynchronous coordination between vocabulary card persistence (`Entry::update_vocabulary`, `finish_vocabulary_sync`) and word-merge transcript edits (`commit_word_edit`, `Entry::save_edits`, `apply_vocabulary_after_merge`).

## Plain-language promise & user harm

- **Property 1 (`DiskCardMatchesWord`):** Every saved vocabulary card in `vocabulary.json` must point to the exact word at that `(row, column)` in `transcript.json`, with no duplicates or out-of-bounds indices. **Harm if broken:** Reopening a transcript attaches a saved card to the wrong word (or drops it silently).
- **Property 2 (`UiCardMatchesWordAndNoDuplicates`):** Every vocabulary card in `Workspace.vocabulary` must point to the exact word at that `(row, column)` in `Workspace.transcript`, with no duplicates. **Harm if broken:** Clicking a vocabulary card seeks to the wrong timestamp or renders duplicate/corrupted cards.
- **Property 3 (`QuiescentMatchesUserIntent`):** Once all background sync and edit tasks finish with no disk errors, both UI cards and `vocabulary.json` must equal the exact set of unmerged, undeleted cards the user saved. **Harm if broken:** A deleted card silently resurrects, a neighbor card is silently deleted, or a newly added card disappears.

## Coverage & sync commit

**Sync commit:** `b599d8e`

Covered files and functions:

- `src/app.rs`: `Workspace::can_edit_document`, `Workspace::commit_word_edit`, `Message::EditStored` handler
- `src/app/vocabulary.rs`: `SyncState`, `remap_position_after_merge`, `adjust_lookups_after_merge`, `Workspace::lookup_word`, `Workspace::delete_vocabulary`, `Workspace::apply_vocabulary_after_merge`, `Workspace::next_vocabulary_sync`, `Workspace::finish_vocabulary_sync`, `Workspace::update_vocabulary`
- `src/app/history.rs`: `Entry::save_edits`, `Entry::update_vocabulary`

Check whether your change touches covered code:

```powershell
git diff --name-only b599d8e -- src/app.rs src/app/vocabulary.rs src/app/history.rs
```

Only advance `SYNC_COMMIT` inside `scripts/check_protocol.mjs` and in this file **after** confirming that every modeled transition and guard extractor still faithfully describes the code at the new commit.

## Run the check

Requires Node.js (`node >= 18`; verified on `v26.13.1`, zero npm dependencies).

```powershell
# Check the current repository code as written (default)
node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs

# Machine-readable JSON output
node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs --json

# Regression check for the 6 currently-working guards while the 2 open findings at b599d8e remain unfixed
node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs --simulate-fix
```

Exit code `0` means all 3 safety invariants hold across every reachable state in scope; exit code `1` means at least one invariant was violated and prints the shortest BFS counterexample in the code's function names.

## Open findings recorded at commit `b599d8e`

At commit `b599d8e`, `check_protocol.mjs` **intentionally fails** because the real code breaks all 3 invariants through two distinct concurrency bugs:

1. **In-flight vocabulary sync vs. word-merge race (`DiskCardMatchesWord`, `UiCardMatchesWordAndNoDuplicates`, `QuiescentMatchesUserIntent`):**
   - `can_edit_document()` (`src/app.rs`) does not block while `self.vocabulary_sync.in_flight` is true, and `apply_vocabulary_after_merge()` (`src/app/vocabulary.rs`) does not invalidate an already in-flight vocabulary sync.
   - **Lookup + merge (4 steps):** User looks up `W2` at col 2 (`in_flight = true`, `pending = [2:W2]`) → user merges span `0..=1` (`commit_word_edit`) → `Entry::save_edits` acquires `.rename.lock` first and shifts transcript to `[W01, W2, W3]` → `Entry::update_vocabulary` acquires `.rename.lock` second and writes pre-merge `(col=2, "W2")` onto `vocabulary.json`, where col 2 is now `"W3"`.
   - **Delete + merge (5 steps):** With cards `W2` (col 2) and `W3` (col 3), user deletes `W2` (`removed = Some(2)`) → user merges span `0..=1` → `Entry::save_edits` shifts `vocabulary.json` to `[(1, W2), (2, W3)]` → `Entry::update_vocabulary` removes col 2, **silently deleting `W3` (the wrong card) and keeping `W2` alive**.
2. **Double-clicked delete drops a subsequent re-lookup (`QuiescentMatchesUserIntent`):**
   - `next_vocabulary_sync()` (`src/app/vocabulary.rs`) pops `position` from `pending_removals` when launching the in-flight task while the card stays clickable in the UI (`src/app/ui/vocabulary.rs`).
   - Clicking delete twice on `W2` queues a second removal of `W2`. After the first delete finishes and launches the second, if the user re-looks up `W2` before the second delete returns, `update_vocabulary()` drops the freshly added unsaved `W2` because `Some(position) == removed`.

With both bugs fixed (`--simulate-fix`), all 3 invariants pass across all 502 reachable states in ~4ms.

## Distinguishing a real bug from a modeling error

1. **Extraction error (`Model extraction failed`):** A covered Rust function was renamed or moved. Update `extractCodeGuards()` in `scripts/check_protocol.mjs` to point to the new signature, and re-verify that every transition matches the new control flow.
2. **Real protocol bug vs. stale model:** Open each function named in the shortest counterexample trace (`lookup_word`, `delete_vocabulary`, `commit_word_edit`, `Entry::save_edits`, `Entry::update_vocabulary`, `finish_vocabulary_sync`, `Message::EditStored`) and check whether the step order in the trace is actually possible in the code.
   - If the code allows every step in the trace, it is a **real bug** — do not weaken the invariants or add fake guards to make the model pass.
   - If you added a genuinely new synchronization mechanism in Rust (for example, a new lock, channel ordering, or state check) that the extractor does not recognize yet, update both `extractCodeGuards()` and the corresponding transition in `scripts/check_protocol.mjs`, prove the updated check catches a scratch break, and advance `SYNC_COMMIT`.

## Scope, bounds, and assumptions

**Verified within bounds:**
- Transcript A: single row of 4 words `["W0", "W1", "W2", "W3"]`, one merge on span `0..=1` producing `["W01", "W2", "W3"]`.
- Transcript B: single row of 4 words `["B0", "B1", "B2", "B3"]`, one optional transcript switch (`SyncState::reset()`).
- Arbitrary interleaving of UI actions (`lookup_word`, `delete_vocabulary`, `commit_word_edit`, `switch_transcript`), `.rename.lock`-serialized disk executions (`Entry::save_edits`, `Entry::update_vocabulary`), and async UI completion deliveries (`finish_vocabulary_sync`, `Message::EditStored`), up to trace depth 10 across two initial scenarios (`empty-vocab` and `two-existing-cards-W2-W3`).

**Not covered:**
- Multi-process filesystem contention outside `.rename.lock` or external manual edits to `vocabulary.json`.
- Partial/corrupt JSON writes, disk-full failures, or OS crash recovery between writing `transcript.json` and writing `vocabulary.json` inside `Entry::save_edits`.
- Multi-row merges or GPUI focus/rendering behavior (covered by `verify-listenfolio`).
