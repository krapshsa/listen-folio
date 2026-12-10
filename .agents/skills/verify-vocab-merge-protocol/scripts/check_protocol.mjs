#!/usr/bin/env node
/**
 * Exhaustive explicit-state BFS model checker for ListenFolio's
 * Vocabulary Card Sync & Word-Merge Coordination Protocol.
 *
 * Covered source files (checked directly for guard extraction):
 *   - src/app.rs              (can_edit_document, commit_word_edit, Message::EditStored)
 *   - src/app/vocabulary.rs   (SyncState, remap_position_after_merge, adjust_lookups_after_merge,
 *                              apply_vocabulary_after_merge, next_vocabulary_sync,
 *                              finish_vocabulary_sync, update_vocabulary)
 *   - src/app/history.rs      (Entry::save_edits, Entry::update_vocabulary)
 *
 * Usage:
 *   node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs
 *   node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs --json
 *   node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs --simulate-fix
 */

import fs from "node:fs";
import path from "node:path";
import { execSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "../../../..");

const SYNC_COMMIT = "b599d8e";
const COVERED_FILES = [
  "src/app.rs",
  "src/app/vocabulary.rs",
  "src/app/history.rs",
];

const args = new Set(process.argv.slice(2));
const JSON_MODE = args.has("--json");
const SIMULATE_FIX = args.has("--simulate-fix");

function readSource(relPath) {
  return fs.readFileSync(path.join(REPO_ROOT, relPath), "utf8");
}

function extractFunctionBody(source, signaturePattern) {
  const match = signaturePattern.exec(source);
  if (!match) {
    return null;
  }
  const openBrace = source.indexOf("{", match.index);
  if (openBrace === -1) return null;
  let depth = 0;
  for (let i = openBrace; i < source.length; i++) {
    const ch = source[i];
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) {
        return source.slice(openBrace, i + 1);
      }
    }
  }
  return null;
}

function extractCodeGuards() {
  const appRs = readSource("src/app.rs");
  const vocabRs = readSource("src/app/vocabulary.rs");
  const historyRs = readSource("src/app/history.rs");

  const canEditFn = extractFunctionBody(appRs, /fn\s+can_edit_document\s*\(/);
  const commitEditFn = extractFunctionBody(appRs, /fn\s+commit_word_edit\s*\(/);
  const deleteVocabFn = extractFunctionBody(vocabRs, /fn\s+delete_vocabulary\s*\(/);
  const lookupWordFn = extractFunctionBody(vocabRs, /fn\s+lookup_word\s*\(/);
  const nextSyncFn = extractFunctionBody(vocabRs, /fn\s+next_vocabulary_sync\s*\(/);
  const finishSyncFn = extractFunctionBody(vocabRs, /fn\s+finish_vocabulary_sync\s*\(/);
  const applyMergeFn = extractFunctionBody(vocabRs, /fn\s+apply_vocabulary_after_merge\s*\(/);
  const updateVocabUiFn = extractFunctionBody(vocabRs, /fn\s+update_vocabulary\s*\(/);
  const remapFn = extractFunctionBody(vocabRs, /fn\s+remap_position_after_merge\s*\(/);
  const saveEditsFn = extractFunctionBody(historyRs, /fn\s+save_edits\s*\(/);

  const missing = [];
  if (!canEditFn) missing.push("src/app.rs::can_edit_document");
  if (!commitEditFn) missing.push("src/app.rs::commit_word_edit");
  if (!deleteVocabFn) missing.push("src/app/vocabulary.rs::delete_vocabulary");
  if (!lookupWordFn) missing.push("src/app/vocabulary.rs::lookup_word");
  if (!nextSyncFn) missing.push("src/app/vocabulary.rs::next_vocabulary_sync");
  if (!finishSyncFn) missing.push("src/app/vocabulary.rs::finish_vocabulary_sync");
  if (!applyMergeFn) missing.push("src/app/vocabulary.rs::apply_vocabulary_after_merge");
  if (!updateVocabUiFn) missing.push("src/app/vocabulary.rs::update_vocabulary");
  if (!remapFn) missing.push("src/app/vocabulary.rs::remap_position_after_merge");
  if (!saveEditsFn) missing.push("src/app/history.rs::Entry::save_edits");
  if (missing.length > 0) {
    throw new Error(
      `Model extraction failed; expected functions not found: ${missing.join(", ")}`
    );
  }

  return {
    // 1. Does commit_word_edit / can_edit_document block while vocabulary_sync.in_flight is true?
    editBlocksWhileVocabInFlight:
      /!self\.vocabulary_sync\.in_flight/.test(canEditFn) ||
      /self\.vocabulary_sync\.in_flight/.test(commitEditFn),

    // 2. Does a merge invalidate in-flight vocabulary syncs via generation bump/reset?
    mergeBumpsVocabGeneration:
      /vocabulary_sync\.(reset|generation)/.test(commitEditFn) ||
      /vocabulary_sync\.(reset|generation)/.test(applyMergeFn),

    // 3. Does delete_vocabulary deduplicate against an already in-flight removal (and lookup cancel queued removal)?
    deleteDeduplicatesInFlight:
      /in_flight_removal|removing/.test(deleteVocabFn) &&
      /pending_removals\.retain/.test(lookupWordFn),

    // 4. Does next_vocabulary_sync refuse to launch while saving_document is true?
    vocabSyncBlocksWhileSavingDoc: /self\.saving_document/.test(nextSyncFn),

    // 5. Does finish_vocabulary_sync reject stale-generation completions?
    finishSyncChecksGeneration:
      /outcome\.generation\s*!=\s*self\.vocabulary_sync\.generation/.test(finishSyncFn),

    // 6. Does Entry::save_edits adjust vocabulary.json on disk under .rename.lock?
    diskSaveAdjustsVocab:
      /lock_history/.test(saveEditsFn) &&
      /adjust_lookups_after_merge/.test(saveEditsFn),

    // 7. Does apply_vocabulary_after_merge remap pending_removals?
    applyMergeRemapsPendingRemovals:
      /pending_removals\.retain_mut/.test(applyMergeFn) &&
      /remap_position_after_merge/.test(applyMergeFn),

    // 8. Does UI update_vocabulary preserve unsaved cards not removed and not in saved?
    uiUpdatePreservesUnsaved:
      /!card\.persisted/.test(updateVocabUiFn) &&
      /Some\(position\)\s*!=\s*removed/.test(updateVocabUiFn),

    // 9. Does remap_position_after_merge shift trailing columns by removed_count?
    remapShiftsTrailing:
      /span\.removed_count\(\)/.test(remapFn) &&
      /position\.1\s*<=\s*span\.end_column/.test(remapFn),
  };
}

function checkGitSyncDrift() {
  try {
    const out = execSync(
      `git diff --name-only ${SYNC_COMMIT} -- ${COVERED_FILES.join(" ")}`,
      { cwd: REPO_ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }
    ).trim();
    const head = execSync("git rev-parse --short HEAD", {
      cwd: REPO_ROOT,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    return {
      head,
      syncCommit: SYNC_COMMIT,
      driftedFiles: out ? out.split(/\r?\n/).filter(Boolean) : [],
    };
  } catch {
    return { head: "unknown", syncCommit: SYNC_COMMIT, driftedFiles: [] };
  }
}

// ---------------------------------------------------------------------------
// Bounded Formal Model
// ---------------------------------------------------------------------------
// Transcript A (active initially): single row 0 with 4 words:
//   Pre-merge:  ["W0", "W1", "W2", "W3"]   (cols 0, 1, 2, 3)
//   Merge span: (row=0, start=0, end=1), removed_count=1
//   Post-merge: ["W01", "W2", "W3"]        (cols 0, 1, 2)
//
// Transcript B (switch target): single row 0 with 4 words ["B0", "B1", "B2", "B3"],
//   saved vocabulary initially [].
//
// Operations modeled (every transition corresponds to an indivisible UI or
// lock-protected disk step in the real code):
//   - UI LookupWord(col) on W2 or W3          (src/app/vocabulary.rs::lookup_word)
//   - UI DeleteVocabulary(col) on W2 or W3    (src/app/vocabulary.rs::delete_vocabulary)
//   - UI CommitWordMerge(0..=1) [at most 1x]  (src/app.rs::commit_word_edit)
//   - UI SwitchToTranscriptB    [at most 1x]  (src/app.rs::clear_transcript / apply_loaded_vocabulary)
//   - Disk RunVocabTask (acquires .rename.lock)  (src/app/history.rs::Entry::update_vocabulary)
//   - Disk RunEditTask  (acquires .rename.lock)  (src/app/history.rs::Entry::save_edits)
//   - UI FinishVocabTask                      (src/app/vocabulary.rs::finish_vocabulary_sync)
//   - UI FinishEditTask                       (src/app.rs::Message::EditStored)

const PRE_WORDS_A = ["W0", "W1", "W2", "W3"];
const POST_WORDS_A = ["W01", "W2", "W3"];
const WORDS_B = ["B0", "B1", "B2", "B3"];
const MERGE_SPAN = { start: 0, end: 1, removed: 1 };

function remapCol(col, guards) {
  if (col < MERGE_SPAN.start) return col;
  if (col <= MERGE_SPAN.end) return null;
  return guards.remapShiftsTrailing ? col - MERGE_SPAN.removed : col;
}

function adjustListAfterMerge(list, guards) {
  const out = [];
  for (const item of list) {
    const nextCol = remapCol(item.col, guards);
    if (nextCol !== null) {
      out.push({ col: nextCol, word: item.word });
    }
  }
  return out;
}

function cloneState(s) {
  return {
    activeDoc: s.activeDoc, // "A" | "B"
    generation: s.generation,
    inFlight: s.inFlight,
    savingDoc: s.savingDoc,
    vocabError: s.vocabError,
    // UI state for currently active doc
    uiMergedA: s.uiMergedA,
    uiCards: s.uiCards.map((c) => ({ ...c })), // { col, word, persisted }
    pendingRemovals: [...s.pendingRemovals],   // number[]
    // Disk state for doc A and doc B
    diskMergedA: s.diskMergedA,
    diskVocabA: s.diskVocabA.map((c) => ({ ...c })), // { col, word }
    diskVocabB: s.diskVocabB.map((c) => ({ ...c })),
    // Ground-truth user intent for doc A (what surviving words the user expects)
    intentWordsA: [...s.intentWordsA], // sorted unique word names among W2, W3
    // In-flight background tasks (pending disk execution or waiting to deliver to UI)
    vocabTask: s.vocabTask
      ? {
          ...s.vocabTask,
          pending: s.vocabTask.pending.map((c) => ({ ...c })),
          result: s.vocabTask.result ? s.vocabTask.result.map((c) => ({ ...c })) : null,
        }
      : null,
    editTask: s.editTask
      ? {
          ...s.editTask,
          savedVocab: s.editTask.savedVocab
            ? s.editTask.savedVocab.map((c) => ({ ...c }))
            : null,
        }
      : null,
    mergeStarted: s.mergeStarted,
    switchedToB: s.switchedToB,
  };
}

function stateKey(s) {
  return JSON.stringify([
    s.activeDoc,
    s.generation,
    s.inFlight ? 1 : 0,
    s.savingDoc ? 1 : 0,
    s.vocabError ? 1 : 0,
    s.uiMergedA ? 1 : 0,
    s.uiCards.map((c) => `${c.col}:${c.word}:${c.persisted ? 1 : 0}`),
    s.pendingRemovals,
    s.diskMergedA ? 1 : 0,
    s.diskVocabA.map((c) => `${c.col}:${c.word}`),
    s.diskVocabB.map((c) => `${c.col}:${c.word}`),
    s.intentWordsA,
    s.vocabTask
      ? [
          s.vocabTask.doc,
          s.vocabTask.gen,
          s.vocabTask.phase,
          s.vocabTask.removed,
          s.vocabTask.pending.map((c) => `${c.col}:${c.word}`),
          s.vocabTask.result ? s.vocabTask.result.map((c) => `${c.col}:${c.word}`) : null,
        ]
      : null,
    s.editTask
      ? [
          s.editTask.phase,
          s.editTask.savedVocab
            ? s.editTask.savedVocab.map((c) => `${c.col}:${c.word}`)
            : null,
        ]
      : null,
    s.mergeStarted ? 1 : 0,
    s.switchedToB ? 1 : 0,
  ]);
}

function maybeFlushVocabSync(s, guards) {
  if (s.inFlight) return;
  if (guards.vocabSyncBlocksWhileSavingDoc && s.savingDoc) return;
  if (s.vocabTask !== null) return; // bounded to 1 task if already queued
  const removed = s.pendingRemovals.length > 0 ? s.pendingRemovals.shift() : null;
  const pending = s.uiCards
    .filter((c) => !c.persisted)
    .map((c) => ({ col: c.col, word: c.word }));
  if (removed === null && pending.length === 0) return;

  s.inFlight = true;
  s.vocabTask = {
    doc: s.activeDoc,
    gen: s.generation,
    phase: "queued", // "queued" -> "done"
    pending,
    removed,
    result: null,
  };
}

function uiApplyUpdateVocabulary(s, saved, removed, guards) {
  s.vocabError = false;
  const uiWords =
    s.activeDoc === "A" ? (s.uiMergedA ? POST_WORDS_A : PRE_WORDS_A) : WORDS_B;

  const same =
    saved.length === s.uiCards.length &&
    saved.every(
      (item, idx) =>
        item.col === s.uiCards[idx].col && item.word === s.uiCards[idx].word
    );
  if (same) {
    for (const card of s.uiCards) card.persisted = true;
    return;
  }

  const savedCols = new Set(saved.map((item) => item.col));
  const stillUnsaved = guards.uiUpdatePreservesUnsaved
    ? s.uiCards.filter(
        (card) =>
          !card.persisted &&
          card.col !== removed &&
          !savedCols.has(card.col)
      )
    : [];

  const next = [];
  for (const item of saved) {
    // Mirrors src/app/vocabulary.rs:437 `document.word_at(lookup.row, lookup.column)?;`
    if (item.col >= 0 && item.col < uiWords.length) {
      next.push({ col: item.col, word: item.word, persisted: true });
    }
  }
  for (const card of stillUnsaved) {
    next.push(card);
  }
  s.uiCards = next;
}

function checkInvariants(s) {
  const violations = [];

  // Invariant 1: DiskCardMatchesWord (Transcript A on disk)
  const diskWordsA = s.diskMergedA ? POST_WORDS_A : PRE_WORDS_A;
  const seenDiskWordsA = new Set();
  for (const card of s.diskVocabA) {
    if (card.col < 0 || card.col >= diskWordsA.length) {
      violations.push({
        id: "DiskCardMatchesWord",
        detail: `vocabulary.json has out-of-bounds card (${card.col}, "${card.word}") for transcript [${diskWordsA.join(", ")}]`,
      });
    } else if (diskWordsA[card.col] !== card.word) {
      violations.push({
        id: "DiskCardMatchesWord",
        detail: `vocabulary.json card for "${card.word}" points to column ${card.col}, which is now word "${diskWordsA[card.col]}" in [${diskWordsA.join(", ")}]`,
      });
    }
    if (seenDiskWordsA.has(card.word)) {
      violations.push({
        id: "DiskCardMatchesWord",
        detail: `vocabulary.json contains duplicate card for "${card.word}"`,
      });
    }
    seenDiskWordsA.add(card.word);
  }

  // Invariant 2: UiCardMatchesWordAndNoDuplicates (active transcript in Workspace.vocabulary)
  const uiWords =
    s.activeDoc === "A" ? (s.uiMergedA ? POST_WORDS_A : PRE_WORDS_A) : WORDS_B;
  const seenUiWords = new Set();
  for (const card of s.uiCards) {
    if (card.col < 0 || card.col >= uiWords.length) {
      violations.push({
        id: "UiCardMatchesWordAndNoDuplicates",
        detail: `Workspace.vocabulary has out-of-bounds card (${card.col}, "${card.word}") for UI transcript [${uiWords.join(", ")}]`,
      });
    } else if (uiWords[card.col] !== card.word) {
      violations.push({
        id: "UiCardMatchesWordAndNoDuplicates",
        detail: `Workspace.vocabulary (${s.activeDoc}) card "${card.word}" points to column ${card.col}, which is word "${uiWords[card.col]}" in [${uiWords.join(", ")}]`,
      });
    }
    if (seenUiWords.has(card.word)) {
      violations.push({
        id: "UiCardMatchesWordAndNoDuplicates",
        detail: `Workspace.vocabulary contains duplicate card for "${card.word}"`,
      });
    }
    seenUiWords.add(card.word);
  }

  // Invariant 3: QuiescentMatchesUserIntent (when activeDoc == A and all syncs/edits drained)
  const quiescentA =
    s.activeDoc === "A" &&
    !s.inFlight &&
    !s.savingDoc &&
    s.vocabTask === null &&
    s.editTask === null &&
    s.pendingRemovals.length === 0 &&
    s.uiCards.every((c) => c.persisted) &&
    !s.vocabError;

  if (quiescentA) {
    const uiWordSet = [...new Set(s.uiCards.map((c) => c.word))].sort();
    const diskWordSet = [...new Set(s.diskVocabA.map((c) => c.word))].sort();
    const expected = [...s.intentWordsA].sort();
    if (
      uiWordSet.join(",") !== expected.join(",") ||
      diskWordSet.join(",") !== expected.join(",")
    ) {
      violations.push({
        id: "QuiescentMatchesUserIntent",
        detail: `Quiescent mismatch: expected cards [${expected.join(", ")}], UI has [${uiWordSet.join(", ")}], disk has [${diskWordSet.join(", ")}]`,
      });
    }
  }

  return violations;
}

function nextTransitions(s, guards) {
  const out = [];

  // 1. UI: Lookup W2 or W3 on Transcript A (when not already in uiCards)
  if (s.activeDoc === "A") {
    const words = s.uiMergedA ? POST_WORDS_A : PRE_WORDS_A;
    for (const targetWord of ["W2", "W3"]) {
      const col = words.indexOf(targetWord);
      if (col !== -1 && !s.uiCards.some((c) => c.col === col)) {
        const ns = cloneState(s);
        if (guards.deleteDeduplicatesInFlight) {
          ns.pendingRemovals = ns.pendingRemovals.filter((c) => c !== col);
        }
        ns.uiCards.push({ col, word: targetWord, persisted: false });
        if (!ns.intentWordsA.includes(targetWord)) {
          ns.intentWordsA = [...ns.intentWordsA, targetWord].sort();
        }
        maybeFlushVocabSync(ns, guards);
        out.push({
          label: `UI lookup_word(row=0, col=${col}, "${targetWord}")`,
          state: ns,
        });
      }
    }

    // 2. UI: Delete existing card on Transcript A
    for (const card of s.uiCards) {
      const alreadyInFlightRemoving =
        guards.deleteDeduplicatesInFlight &&
        s.vocabTask !== null &&
        s.vocabTask.doc === "A" &&
        s.vocabTask.removed === card.col;
      if (!s.pendingRemovals.includes(card.col) && !alreadyInFlightRemoving) {
        const ns = cloneState(s);
        ns.pendingRemovals.push(card.col);
        ns.intentWordsA = ns.intentWordsA.filter((w) => w !== card.word);
        maybeFlushVocabSync(ns, guards);
        out.push({
          label: `UI delete_vocabulary(row=0, col=${card.col}, "${card.word}")`,
          state: ns,
        });
      }
    }

    // 3. UI: Commit word merge on span 0..=1 (at most once)
    const canCommitEdit =
      !s.mergeStarted &&
      !s.savingDoc &&
      (!guards.editBlocksWhileVocabInFlight || !s.inFlight);

    if (canCommitEdit) {
      const ns = cloneState(s);
      ns.mergeStarted = true;
      ns.savingDoc = true;
      if (guards.mergeBumpsVocabGeneration) {
        ns.generation += 1;
        ns.inFlight = false;
      }
      ns.editTask = { phase: "queued", savedVocab: null };
      out.push({
        label: `UI commit_word_edit(merge span 0..=1 -> "W01")`,
        state: ns,
      });
    }

    // 4. UI: Switch from Transcript A to Transcript B (at most once, blocked when savingDoc)
    if (!s.switchedToB && !s.savingDoc) {
      const ns = cloneState(s);
      ns.switchedToB = true;
      ns.activeDoc = "B";
      ns.generation += 1; // SyncState::reset()
      ns.inFlight = false;
      ns.pendingRemovals = [];
      ns.uiCards = ns.diskVocabB.map((c) => ({ ...c, persisted: true }));
      ns.vocabError = false;
      out.push({
        label: `UI switch_transcript(A -> B) [SyncState::reset]`,
        state: ns,
      });
    }
  }

  // 5. Disk: Run queued Entry::update_vocabulary under .rename.lock
  if (s.vocabTask && s.vocabTask.phase === "queued") {
    const ns = cloneState(s);
    const task = ns.vocabTask;
    const diskList = task.doc === "A" ? ns.diskVocabA : ns.diskVocabB;
    let saved = diskList.filter((item) => item.col !== task.removed);
    const existingCols = new Set(saved.map((item) => item.col));
    for (const p of task.pending) {
      if (p.col !== task.removed && !existingCols.has(p.col)) {
        existingCols.add(p.col);
        saved.push({ col: p.col, word: p.word });
      }
    }
    if (task.doc === "A") ns.diskVocabA = saved;
    else ns.diskVocabB = saved;
    task.phase = "done";
    task.result = saved.map((c) => ({ ...c }));
    out.push({
      label: `Disk Entry::update_vocabulary(doc=${task.doc}, pending=[${task.pending
        .map((c) => `${c.col}:${c.word}`)
        .join(",")}], removed=${task.removed ?? "None"})`,
      state: ns,
    });
  }

  // 6. Disk: Run queued Entry::save_edits under .rename.lock
  if (s.editTask && s.editTask.phase === "queued") {
    const ns = cloneState(s);
    ns.diskMergedA = true;
    if (guards.diskSaveAdjustsVocab) {
      ns.diskVocabA = adjustListAfterMerge(ns.diskVocabA, guards);
    }
    ns.editTask.phase = "done";
    ns.editTask.savedVocab = ns.diskVocabA.map((c) => ({ ...c }));
    out.push({
      label: `Disk Entry::save_edits(merge 0..=1, adjusted vocabulary.json)`,
      state: ns,
    });
  }

  // 7. UI: Deliver finished VocabTask (finish_vocabulary_sync)
  if (s.vocabTask && s.vocabTask.phase === "done") {
    const ns = cloneState(s);
    const task = ns.vocabTask;
    ns.vocabTask = null;
    const stale =
      guards.finishSyncChecksGeneration && task.gen !== ns.generation;
    if (!stale) {
      ns.inFlight = false;
      uiApplyUpdateVocabulary(ns, task.result, task.removed, guards);
      maybeFlushVocabSync(ns, guards);
    }
    out.push({
      label: `UI finish_vocabulary_sync(doc=${task.doc}, gen=${task.gen}${
        stale ? ", dropped-stale" : ""
      })`,
      state: ns,
    });
  }

  // 8. UI: Deliver finished EditTask (Message::EditStored)
  if (s.editTask && s.editTask.phase === "done") {
    const ns = cloneState(s);
    const savedVocab = ns.editTask.savedVocab;
    ns.editTask = null;
    ns.savingDoc = false;
    if (ns.activeDoc === "A") {
      ns.uiMergedA = true;
      // Mirrors apply_vocabulary_after_merge
      const remappedCards = [];
      for (const card of ns.uiCards) {
        const nextCol = remapCol(card.col, guards);
        if (nextCol !== null) {
          remappedCards.push({ ...card, col: nextCol });
        }
      }
      ns.uiCards = remappedCards;
      if (guards.applyMergeRemapsPendingRemovals) {
        const remappedRemovals = [];
        for (const col of ns.pendingRemovals) {
          const nextCol = remapCol(col, guards);
          if (nextCol !== null) remappedRemovals.push(nextCol);
        }
        ns.pendingRemovals = remappedRemovals;
      }
      if (guards.mergeBumpsVocabGeneration) {
        ns.generation += 1;
        ns.inFlight = false;
      }
      if (savedVocab !== null) {
        uiApplyUpdateVocabulary(ns, savedVocab, null, guards);
      }
      maybeFlushVocabSync(ns, guards);
    }
    out.push({
      label: `UI Message::EditStored(apply_vocabulary_after_merge + save_vocabulary)`,
      state: ns,
    });
  }

  return out;
}

function runModelCheck(guards, initialConfigs) {
  const visited = new Set();
  const queue = [];
  const findingsByInvariant = new Map(); // invariantId -> { trace, detail, scenario }

  for (const cfg of initialConfigs) {
    const k = stateKey(cfg.state);
    if (!visited.has(k)) {
      visited.add(k);
      queue.push({ state: cfg.state, trace: [`Init(${cfg.name})`], scenario: cfg.name });
    }
  }

  let head = 0;
  let transitionsExplored = 0;
  while (head < queue.length) {
    const node = queue[head++];
    const violations = checkInvariants(node.state);
    for (const v of violations) {
      if (!findingsByInvariant.has(v.id)) {
        findingsByInvariant.set(v.id, {
          invariant: v.id,
          scenario: node.scenario,
          detail: v.detail,
          steps: node.trace.length - 1,
          trace: node.trace,
        });
      }
    }

    // Explore successors (even if a violation was recorded for another invariant,
    // keep searching up to full state space so every invariant gets its shortest trace)
    if (node.trace.length >= 10) continue;
    for (const step of nextTransitions(node.state, guards)) {
      transitionsExplored++;
      const k = stateKey(step.state);
      if (!visited.has(k)) {
        visited.add(k);
        queue.push({
          state: step.state,
          trace: [...node.trace, step.label],
          scenario: node.scenario,
        });
      }
    }
  }

  return {
    statesExplored: visited.size,
    transitionsExplored,
    findings: [...findingsByInvariant.values()],
  };
}

function makeInitialConfigs() {
  const base = {
    activeDoc: "A",
    generation: 0,
    inFlight: false,
    savingDoc: false,
    vocabError: false,
    uiMergedA: false,
    pendingRemovals: [],
    diskMergedA: false,
    diskVocabB: [],
    vocabTask: null,
    editTask: null,
    mergeStarted: false,
    switchedToB: false,
  };
  return [
    {
      name: "empty-vocab",
      state: {
        ...base,
        uiCards: [],
        diskVocabA: [],
        intentWordsA: [],
      },
    },
    {
      name: "two-existing-cards-W2-W3",
      state: {
        ...base,
        uiCards: [
          { col: 2, word: "W2", persisted: true },
          { col: 3, word: "W3", persisted: true },
        ],
        diskVocabA: [
          { col: 2, word: "W2" },
          { col: 3, word: "W3" },
        ],
        intentWordsA: ["W2", "W3"],
      },
    },
  ];
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------
const extractedGuards = extractCodeGuards();
const guards = SIMULATE_FIX
  ? {
      ...extractedGuards,
      editBlocksWhileVocabInFlight: true,
      mergeBumpsVocabGeneration: true,
      deleteDeduplicatesInFlight: true,
    }
  : extractedGuards;

const drift = checkGitSyncDrift();
const startMs = Date.now();
const result = runModelCheck(guards, makeInitialConfigs());
const elapsedMs = Date.now() - startMs;

const report = {
  tool: "listenfolio-vocab-merge-bfs-model-checker/1",
  mode: SIMULATE_FIX ? "simulate-fix" : "code-truth",
  git: drift,
  guards,
  bounds: {
    transcriptA: "4 words [W0,W1,W2,W3], merge span 0..=1 -> [W01,W2,W3]",
    transcriptB: "4 words [B0,B1,B2,B3], switchable once",
    maxTraceDepth: 10,
    initialScenarios: ["empty-vocab", "two-existing-cards-W2-W3"],
  },
  statesExplored: result.statesExplored,
  transitionsExplored: result.transitionsExplored,
  elapsedMs,
  passed: result.findings.length === 0,
  findings: result.findings,
};

if (JSON_MODE) {
  console.log(JSON.stringify(report, null, 2));
} else {
  console.log(`=== ListenFolio Vocabulary/Merge Protocol Formal Check ===`);
  console.log(`Mode: ${report.mode} | HEAD: ${drift.head} (sync commit: ${drift.syncCommit})`);
  if (drift.driftedFiles.length > 0) {
    console.log(
      `WARNING: Covered files changed since sync commit ${drift.syncCommit}: ${drift.driftedFiles.join(", ")}`
    );
  }
  console.log(`Extracted guards from Rust source:`);
  for (const [k, v] of Object.entries(guards)) {
    console.log(`  - ${k}: ${v}`);
  }
  console.log(
    `Explored ${report.statesExplored} distinct states and ${report.transitionsExplored} transitions in ${elapsedMs}ms.`
  );
  if (report.passed) {
    console.log(`RESULT: PASS (all 3 safety invariants hold across every reachable interleaving in scope).`);
  } else {
    console.log(`RESULT: FAIL (${report.findings.length} invariant(s) violated):`);
    for (const f of report.findings) {
      console.log(`\n[VIOLATION] ${f.invariant} (shortest path: ${f.steps} steps, scenario: ${f.scenario})`);
      console.log(`  Why: ${f.detail}`);
      console.log(`  Shortest counterexample:`);
      f.trace.forEach((step, idx) => {
        console.log(`    ${idx}. ${step}`);
      });
    }
  }
}

process.exit(report.passed ? 0 : 1);
