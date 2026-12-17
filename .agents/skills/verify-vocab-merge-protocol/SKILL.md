---
name: verify-vocab-merge-protocol
description: "Formally verify ListenFolio's asynchronous vocabulary-card sync, multi-word phrase upgrade, and word-merge coordination protocol across src/app.rs, src/app/vocabulary.rs, and src/app/history.rs using an exhaustive explicit-state BFS model checker. Use whenever editing vocabulary persistence, SyncState, phrase upgrades, word-range merging, or document save guards."
---

# Verify vocabulary sync and word-merge protocol

This skill runs an exhaustive explicit-state BFS model checker against ListenFolio's asynchronous coordination between vocabulary card persistence (`Entry::update_vocabulary`, `finish_vocabulary_sync`), multi-word phrase upgrades (`Workspace::upgrade_vocabulary_to_phrase`), and word-merge transcript edits (`commit_word_edit`, `Entry::save_edits`, `apply_vocabulary_after_merge`).

## Plain-language promise and user harm

- **Property 1 (`DiskCardMatchesWord`).** Every saved vocabulary card in `vocabulary.json` points to the exact single-word or multi-word span in `transcript.json`, with no overlapping cards or out-of-bounds indices. Breaking this attaches a reopened card to the wrong words or drops it silently.
- **Property 2 (`UiCardMatchesWordAndNoDuplicates`).** Every vocabulary card in `Workspace.vocabulary` points to the exact word or phrase span in `Workspace.transcript`, with no overlapping or duplicate cards. Breaking this seeks to the wrong timestamp or renders corrupted cards.
- **Property 3 (`QuiescentMatchesUserIntent`).** Once all background sync and edit tasks finish without disk errors, both UI cards and `vocabulary.json` equal the exact set of unmerged, undeleted cards and upgraded phrases the user saved. Breaking this resurrects a deleted card, drops a neighbor card, or loses a newly added card.

## Coverage and sync commit

**Sync commit:** `a8ee0f7`

Covered files and functions:

- `src/app.rs`: `Workspace::can_edit_document`, `Workspace::commit_word_edit`, `Message::EditStored` handler
- `src/app/vocabulary.rs`: `SyncState`, `VocabularySyncGate`, `remap_span_after_merge`, `adjust_lookups_after_merge`, `merge_saved_with_unsaved`, `Workspace::lookup_word`, `Workspace::upgrade_vocabulary_to_phrase`, `Workspace::delete_vocabulary`, `Workspace::apply_vocabulary_after_merge`, `Workspace::next_vocabulary_sync`, `Workspace::finish_vocabulary_sync`, `Workspace::update_vocabulary`
- `src/app/history.rs`: `Entry::save_edits`, `Entry::update_vocabulary`

Check whether your change touches covered code:

```powershell
git diff --name-only a8ee0f7 -- src/app.rs src/app/vocabulary.rs src/app/history.rs
```

Only advance `SYNC_COMMIT` inside `scripts/check_protocol.mjs` and in this file after confirming that every modeled transition and guard extractor faithfully describes the code at the new commit.

## Run the check

Requires Node.js (`node >= 18`, zero npm dependencies).

```powershell
node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs
node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs --json
```

Exit code `0` means all 3 safety invariants hold across every reachable state in scope (760 distinct states and 1,414 transitions). Exit code `1` means at least one invariant was violated and prints the shortest BFS counterexample in the code's function names.

## Distinguishing a real bug from a modeling error

1. **Extraction error (`Model extraction failed`).** A covered Rust function was renamed or moved. Update `extractCodeGuards()` in `scripts/check_protocol.mjs` to point to the new signature, and re-verify that every transition matches the new control flow.
2. **Real protocol bug vs. stale model.** Open each function named in the shortest counterexample trace (`lookup_word`, `upgrade_vocabulary_to_phrase`, `delete_vocabulary`, `commit_word_edit`, `Entry::save_edits`, `Entry::update_vocabulary`, `finish_vocabulary_sync`, `Message::EditStored`) and check whether the step order in the trace is possible in the code.
   - If the code allows every step in the trace, it is a real bug. Do not weaken the invariants or add fake guards to make the model pass.
   - If you added a new synchronization mechanism in Rust that the extractor does not recognize yet, update both `extractCodeGuards()` and the corresponding transition in `scripts/check_protocol.mjs`, prove the updated check catches a scratch break, and advance `SYNC_COMMIT`.

## Scope, bounds, and assumptions

Verified within bounds:
- Transcript A: single row of 4 words `["W0", "W1", "W2", "W3"]`, one leftward phrase upgrade from `W3` to `"W2 W3"` (`2..=3`), and one merge on span `0..=1` producing `["W01", "W2", "W3"]`.
- Transcript B: single row of 4 words `["B0", "B1", "B2", "B3"]`, one optional transcript switch (`SyncState::reset()`).
- Arbitrary interleaving of UI actions (`lookup_word`, `upgrade_vocabulary_to_phrase`, `delete_vocabulary`, `commit_word_edit`, `switch_transcript`), `.rename.lock`-serialized disk executions (`Entry::save_edits`, `Entry::update_vocabulary`), and async UI completion deliveries (`finish_vocabulary_sync`, `Message::EditStored`), up to trace depth 11 across two initial scenarios (`empty-vocab` and `two-existing-cards-W2-W3`).

Not covered:
- Multi-process filesystem contention outside `.rename.lock` or external manual edits to `vocabulary.json`.
- Partial or corrupt JSON writes, disk-full failures, or OS crash recovery between writing `transcript.json` and writing `vocabulary.json` inside `Entry::save_edits`.
- Multi-row merges or GPUI focus and rendering behavior, which `verify-listenfolio` covers end to end.
