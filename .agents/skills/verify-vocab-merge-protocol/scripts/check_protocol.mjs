#!/usr/bin/env node
/**
 * Exhaustive explicit-state BFS model checker for ListenFolio's
 * Vocabulary Card Sync, Multi-Word Phrase Upgrade & Word-Merge Coordination Protocol.
 *
 * Covered source files (checked directly for guard extraction):
 *   - src/app.rs              (can_edit_document, commit_word_edit, Message::EditStored)
 *   - src/app/vocabulary.rs   (SyncState, VocabularySyncGate, remap_span_after_merge,
 *                              adjust_lookups_after_merge, merge_saved_with_unsaved,
 *                              lookup_word, upgrade_vocabulary_to_phrase, delete_vocabulary,
 *                              apply_vocabulary_after_merge, next_vocabulary_sync,
 *                              finish_vocabulary_sync, update_vocabulary)
 *   - src/app/history.rs      (Entry::save_edits, Entry::update_vocabulary)
 *
 * Usage:
 *   node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs
 *   node .agents/skills/verify-vocab-merge-protocol/scripts/check_protocol.mjs --json
 */

import fs from "node:fs";
import path from "node:path";
import { execSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "../../../..");

const SYNC_COMMIT = "a8ee0f7";
const COVERED_FILES = [
  "src/app.rs",
  "src/app/vocabulary.rs",
  "src/app/history.rs",
];

const args = new Set(process.argv.slice(2));
const JSON_MODE = args.has("--json");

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
  const queueRemovalFn = extractFunctionBody(vocabRs, /fn\s+queue_removal\s*\(/);
  const allowsIoFn = extractFunctionBody(vocabRs, /fn\s+allows_io\s*\(/);
  const deleteVocabFn = extractFunctionBody(vocabRs, /fn\s+delete_vocabulary\s*\(/);
  const lookupWordFn = extractFunctionBody(vocabRs, /fn\s+lookup_word\s*\(/);
  const upgradePhraseFn = extractFunctionBody(
    vocabRs,
    /fn\s+upgrade_vocabulary_to_phrase\s*\(/
  );
  const nextSyncFn = extractFunctionBody(vocabRs, /fn\s+next_vocabulary_sync\s*\(/);
  const finishSyncFn = extractFunctionBody(vocabRs, /fn\s+finish_vocabulary_sync\s*\(/);
  const applyMergeFn = extractFunctionBody(
    vocabRs,
    /fn\s+apply_vocabulary_after_merge\s*\(/
  );
  const updateVocabUiFn = extractFunctionBody(vocabRs, /fn\s+update_vocabulary\s*\(/);
  const mergeSavedFn = extractFunctionBody(
    vocabRs,
    /fn\s+merge_saved_with_unsaved\s*\(/
  );
  const remapSpanFn = extractFunctionBody(vocabRs, /fn\s+remap_span_after_merge\s*\(/);
  const saveEditsFn = extractFunctionBody(historyRs, /fn\s+save_edits\s*\(/);
  const diskUpdateVocabFn = extractFunctionBody(
    historyRs,
    /pub\(super\)\s+fn\s+update_vocabulary[\s\S]*?\(/
  );

  const missing = [];
  if (!canEditFn) missing.push("src/app.rs::can_edit_document");
  if (!commitEditFn) missing.push("src/app.rs::commit_word_edit");
  if (!queueRemovalFn) missing.push("src/app/vocabulary.rs::SyncState::queue_removal");
  if (!allowsIoFn) missing.push("src/app/vocabulary.rs::VocabularySyncGate::allows_io");
  if (!deleteVocabFn) missing.push("src/app/vocabulary.rs::delete_vocabulary");
  if (!lookupWordFn) missing.push("src/app/vocabulary.rs::lookup_word");
  if (!upgradePhraseFn) {
    missing.push("src/app/vocabulary.rs::upgrade_vocabulary_to_phrase");
  }
  if (!nextSyncFn) missing.push("src/app/vocabulary.rs::next_vocabulary_sync");
  if (!finishSyncFn) missing.push("src/app/vocabulary.rs::finish_vocabulary_sync");
  if (!applyMergeFn) missing.push("src/app/vocabulary.rs::apply_vocabulary_after_merge");
  if (!updateVocabUiFn) missing.push("src/app/vocabulary.rs::update_vocabulary");
  if (!mergeSavedFn) missing.push("src/app/vocabulary.rs::merge_saved_with_unsaved");
  if (!remapSpanFn) missing.push("src/app/vocabulary.rs::remap_span_after_merge");
  if (!saveEditsFn) missing.push("src/app/history.rs::Entry::save_edits");
  if (!diskUpdateVocabFn) missing.push("src/app/history.rs::Entry::update_vocabulary");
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

    // 3. Does delete_vocabulary deduplicate against an already in-flight removal and lookup cancel queued removal?
    deleteDeduplicatesInFlight:
      /in_flight_removal/.test(queueRemovalFn) &&
      /queue_removal/.test(deleteVocabFn) &&
      /pending_removals\s*\.retain/.test(lookupWordFn),

    // 4. Does next_vocabulary_sync refuse to launch while saving_document is true?
    vocabSyncBlocksWhileSavingDoc:
      /self\.saving_document/.test(nextSyncFn) ||
      (/!self\.saving_document/.test(allowsIoFn) &&
        /vocabulary_sync_gate\(\)\.allows_io\(\)/.test(nextSyncFn)),

    // 5. Does finish_vocabulary_sync reject stale-generation completions?
    finishSyncChecksGeneration:
      /outcome\.generation\s*!=\s*self\.vocabulary_sync\.generation/.test(finishSyncFn),

    // 6. Does Entry::save_edits adjust vocabulary.json on disk under .rename.lock?
    diskSaveAdjustsVocab:
      /lock_history/.test(saveEditsFn) &&
      /adjust_lookups_after_merge/.test(saveEditsFn),

    // 7. Does apply_vocabulary_after_merge remap pending_removals?
    applyMergeRemapsPendingRemovals:
      /pending_removals\s*\.retain_mut/.test(applyMergeFn) &&
      /remap_(?:span|position)_after_merge/.test(applyMergeFn),

    // 8. Does UI update_vocabulary preserve unsaved cards and reconcile overlapping phrase upgrades?
    uiUpdatePreservesUnsaved:
      /!card\.persisted/.test(updateVocabUiFn) &&
      /merge_saved_with_unsaved/.test(updateVocabUiFn) &&
      /overlaps/.test(mergeSavedFn),

    // 9. Does remap_span_after_merge drop overlapping spans and shift trailing spans by removed_count?
    remapShiftsTrailing:
      /merge_span\.removed_count\(\)/.test(remapSpanFn) &&
      /target\.overlaps\(merge_span\)/.test(remapSpanFn),

    // 10. Are removals keyed by WordSpan overlap across disk update, UI reconciliation, and merge remapping?
    spanRemovalMatchesOverlap:
      /saved\.retain[\s\S]*?overlaps/.test(diskUpdateVocabFn) &&
      /still_unsaved[\s\S]*?overlaps/.test(updateVocabUiFn) &&
      /pending_removals\s*\.retain_mut[\s\S]*?remap_span_after_merge/.test(applyMergeFn),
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
// Card representation: { start: number, end: number, word: string, persisted?: boolean }
//   - Single-word cards on W2 or W3 have start === end.
//   - Leftward phrase upgrade replaces W3 (and any overlapping W2) with span [col(W2), col(W3)] ("W2 W3").
//
// Removal representation:
//   - When guards.spanRemovalMatchesOverlap is true: { start, end } (WordSpan), matched by span overlap.
//   - When guards.spanRemovalMatchesOverlap is false: { start, end: start } (point start_column only),
//     matched by item.start === removed.start (the pre-fix point-based deletion behavior).

const PRE_WORDS_A = ["W0", "W1", "W2", "W3"];
const POST_WORDS_A = ["W01", "W2", "W3"];
const WORDS_B = ["B0", "B1", "B2", "B3"];
const MERGE_SPAN = { start: 0, end: 1, removed: 1 };

function spansOverlap(a, b) {
  return a.start <= b.end && b.start <= a.end;
}

function sameSpan(a, b) {
  return a.start === b.start && a.end === b.end;
}

function sameCard(a, b) {
  return a.start === b.start && a.end === b.end && a.word === b.word;
}

function spanContainsCol(span, col) {
  return col >= span.start && col <= span.end;
}

function matchesRemoval(cardOrSpan, removed, guards) {
  if (!removed) return false;
  if (guards.spanRemovalMatchesOverlap) {
    return spansOverlap(cardOrSpan, removed);
  }
  return cardOrSpan.start === removed.start;
}

function remapSpanAfterMerge(span, guards) {
  if (span.end < MERGE_SPAN.start) {
    return { start: span.start, end: span.end };
  }
  if (spansOverlap(span, MERGE_SPAN)) {
    return null;
  }
  const shift = guards.remapShiftsTrailing ? MERGE_SPAN.removed : 0;
  return { start: span.start - shift, end: span.end - shift };
}

function remapRemovalAfterMerge(rem, guards) {
  if (guards.spanRemovalMatchesOverlap) {
    return remapSpanAfterMerge(rem, guards);
  }
  if (rem.start < MERGE_SPAN.start) return { start: rem.start, end: rem.start };
  if (rem.start <= MERGE_SPAN.end) return null;
  const shift = guards.remapShiftsTrailing ? MERGE_SPAN.removed : 0;
  const col = rem.start - shift;
  return { start: col, end: col };
}

function adjustListAfterMerge(list, guards) {
  const out = [];
  for (const item of list) {
    const next = remapSpanAfterMerge(item, guards);
    if (next !== null) {
      out.push({ start: next.start, end: next.end, word: item.word });
    }
  }
  return out;
}

function cloneState(s) {
  return {
    activeDoc: s.activeDoc,
    generation: s.generation,
    inFlight: s.inFlight,
    inFlightRemoval: s.inFlightRemoval ? { ...s.inFlightRemoval } : null,
    savingDoc: s.savingDoc,
    vocabError: s.vocabError,
    uiMergedA: s.uiMergedA,
    uiCards: s.uiCards.map((c) => ({ ...c })),
    pendingRemovals: s.pendingRemovals.map((r) => ({ ...r })),
    diskMergedA: s.diskMergedA,
    diskVocabA: s.diskVocabA.map((c) => ({ ...c })),
    diskVocabB: s.diskVocabB.map((c) => ({ ...c })),
    intentWordsA: [...s.intentWordsA],
    vocabTask: s.vocabTask
      ? {
          ...s.vocabTask,
          removed: s.vocabTask.removed ? { ...s.vocabTask.removed } : null,
          pending: s.vocabTask.pending.map((c) => ({ ...c })),
          result: s.vocabTask.result
            ? s.vocabTask.result.map((c) => ({ ...c }))
            : null,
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
    phraseUpgraded: s.phraseUpgraded,
    switchedToB: s.switchedToB,
  };
}

function fmtSpan(span) {
  return span.start === span.end ? `${span.start}` : `${span.start}..=${span.end}`;
}

function stateKey(s) {
  return JSON.stringify([
    s.activeDoc,
    s.generation,
    s.inFlight ? 1 : 0,
    s.inFlightRemoval ? fmtSpan(s.inFlightRemoval) : null,
    s.savingDoc ? 1 : 0,
    s.vocabError ? 1 : 0,
    s.uiMergedA ? 1 : 0,
    s.uiCards.map((c) => `${fmtSpan(c)}:${c.word}:${c.persisted ? 1 : 0}`),
    s.pendingRemovals.map(fmtSpan),
    s.diskMergedA ? 1 : 0,
    s.diskVocabA.map((c) => `${fmtSpan(c)}:${c.word}`),
    s.diskVocabB.map((c) => `${fmtSpan(c)}:${c.word}`),
    s.intentWordsA,
    s.vocabTask
      ? [
          s.vocabTask.doc,
          s.vocabTask.gen,
          s.vocabTask.phase,
          s.vocabTask.removed ? fmtSpan(s.vocabTask.removed) : null,
          s.vocabTask.pending.map((c) => `${fmtSpan(c)}:${c.word}`),
          s.vocabTask.result
            ? s.vocabTask.result.map((c) => `${fmtSpan(c)}:${c.word}`)
            : null,
        ]
      : null,
    s.editTask
      ? [
          s.editTask.phase,
          s.editTask.savedVocab
            ? s.editTask.savedVocab.map((c) => `${fmtSpan(c)}:${c.word}`)
            : null,
        ]
      : null,
    s.mergeStarted ? 1 : 0,
    s.phraseUpgraded ? 1 : 0,
    s.switchedToB ? 1 : 0,
  ]);
}

function maybeFlushVocabSync(s, guards) {
  if (s.inFlight) return;
  if (guards.vocabSyncBlocksWhileSavingDoc && s.savingDoc) return;
  if (s.vocabTask !== null) return;
  const removed = s.pendingRemovals.length > 0 ? s.pendingRemovals.shift() : null;
  const pending = s.uiCards
    .filter(
      (c) =>
        !c.persisted &&
        !(guards.spanRemovalMatchesOverlap && matchesRemoval(c, removed, guards))
    )
    .map((c) => ({ start: c.start, end: c.end, word: c.word }));
  if (removed === null && pending.length === 0) return;

  s.inFlight = true;
  s.inFlightRemoval = removed ? { ...removed } : null;
  s.vocabTask = {
    doc: s.activeDoc,
    gen: s.generation,
    phase: "queued",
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
    saved.every((item, idx) => sameCard(item, s.uiCards[idx]));
  if (same) {
    for (const card of s.uiCards) card.persisted = true;
    return;
  }

  const stillUnsaved = guards.uiUpdatePreservesUnsaved
    ? s.uiCards.filter(
        (card) =>
          !card.persisted &&
          !matchesRemoval(card, removed, guards) &&
          !saved.some((item) => sameCard(item, card))
      )
    : [];

  const pendingSlots = stillUnsaved.map((card) => ({ ...card }));
  const slotTaken = new Array(pendingSlots.length).fill(false);
  const merged = [];

  for (const lookup of saved) {
    const unsavedIdx = pendingSlots.findIndex(
      (card, idx) => !slotTaken[idx] && spansOverlap(card, lookup)
    );
    if (unsavedIdx !== -1) {
      slotTaken[unsavedIdx] = true;
      merged.push(pendingSlots[unsavedIdx]);
      continue;
    }
    if (merged.some((card) => !card.persisted && spansOverlap(card, lookup))) {
      continue;
    }
    if (lookup.start >= 0 && lookup.end < uiWords.length && lookup.start <= lookup.end) {
      merged.push({
        start: lookup.start,
        end: lookup.end,
        word: lookup.word,
        persisted: true,
      });
    }
  }

  for (let i = 0; i < pendingSlots.length; i++) {
    if (!slotTaken[i]) {
      merged.push(pendingSlots[i]);
    }
  }
  s.uiCards = merged;
}

function expectedSpanText(words, card) {
  return words.slice(card.start, card.end + 1).join(" ");
}

function checkCardListInvariant(cards, words, invariantId, containerLabel) {
  const violations = [];
  for (let i = 0; i < cards.length; i++) {
    const card = cards[i];
    if (card.start < 0 || card.end >= words.length || card.start > card.end) {
      violations.push({
        id: invariantId,
        detail: `${containerLabel} has out-of-bounds card (${fmtSpan(card)}, "${card.word}") for transcript [${words.join(", ")}]`,
      });
    } else {
      const actualText = expectedSpanText(words, card);
      if (actualText !== card.word) {
        violations.push({
          id: invariantId,
          detail: `${containerLabel} card "${card.word}" points to span ${fmtSpan(card)}, which is "${actualText}" in [${words.join(", ")}]`,
        });
      }
    }
    for (let j = 0; j < i; j++) {
      if (spansOverlap(cards[j], card)) {
        violations.push({
          id: invariantId,
          detail: `${containerLabel} contains overlapping or duplicate cards "${cards[j].word}" (${fmtSpan(cards[j])}) and "${card.word}" (${fmtSpan(card)})`,
        });
      }
    }
  }
  return violations;
}

function checkInvariants(s) {
  const diskWordsA = s.diskMergedA ? POST_WORDS_A : PRE_WORDS_A;
  const uiWords =
    s.activeDoc === "A" ? (s.uiMergedA ? POST_WORDS_A : PRE_WORDS_A) : WORDS_B;

  const violations = [
    ...checkCardListInvariant(
      s.diskVocabA,
      diskWordsA,
      "DiskCardMatchesWord",
      "vocabulary.json"
    ),
    ...checkCardListInvariant(
      s.uiCards,
      uiWords,
      "UiCardMatchesWordAndNoDuplicates",
      `Workspace.vocabulary (${s.activeDoc})`
    ),
  ];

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

  if (s.activeDoc === "A") {
    const words = s.uiMergedA ? POST_WORDS_A : PRE_WORDS_A;

    // 1. UI: Lookup W2 or W3 on Transcript A (when no UI card currently covers that column)
    for (const targetWord of ["W2", "W3"]) {
      const col = words.indexOf(targetWord);
      if (col !== -1 && !s.uiCards.some((c) => spanContainsCol(c, col))) {
        const ns = cloneState(s);
        const targetSpan = { start: col, end: col };
        if (guards.deleteDeduplicatesInFlight) {
          ns.pendingRemovals = ns.pendingRemovals.filter(
            (rem) => !matchesRemoval(targetSpan, rem, guards)
          );
        }
        ns.uiCards.push({ start: col, end: col, word: targetWord, persisted: false });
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

    // 2. UI: Leftward phrase upgrade from W3 to "W2 W3" (at most once)
    const col2 = words.indexOf("W2");
    const col3 = words.indexOf("W3");
    const hasW3Single = s.uiCards.some(
      (c) => c.start === col3 && c.end === col3 && c.word === "W3"
    );
    const phraseSpan = { start: col2, end: col3 };
    const blockedByInFlightRemoval =
      s.inFlightRemoval !== null &&
      (guards.spanRemovalMatchesOverlap
        ? spansOverlap(s.inFlightRemoval, phraseSpan)
        : spanContainsCol(phraseSpan, s.inFlightRemoval.start));

    if (
      !s.phraseUpgraded &&
      !s.savingDoc &&
      col2 !== -1 &&
      col3 === col2 + 1 &&
      hasW3Single &&
      !blockedByInFlightRemoval
    ) {
      const ns = cloneState(s);
      ns.phraseUpgraded = true;
      ns.pendingRemovals = ns.pendingRemovals.filter((rem) =>
        guards.spanRemovalMatchesOverlap
          ? !spansOverlap(rem, phraseSpan)
          : !spanContainsCol(phraseSpan, rem.start)
      );
      let insertAt = ns.uiCards.findIndex(
        (c) => c.start === col3 && c.end === col3
      );
      const kept = [];
      for (let i = 0; i < ns.uiCards.length; i++) {
        if (spansOverlap(ns.uiCards[i], phraseSpan)) {
          insertAt = insertAt === -1 ? i : Math.min(insertAt, i);
        } else {
          kept.push(ns.uiCards[i]);
        }
      }
      const slot = Math.min(Math.max(insertAt, 0), kept.length);
      kept.splice(slot, 0, {
        start: col2,
        end: col3,
        word: "W2 W3",
        persisted: false,
      });
      ns.uiCards = kept;
      ns.intentWordsA = [
        ...ns.intentWordsA.filter((w) => w !== "W2" && w !== "W3" && w !== "W2 W3"),
        "W2 W3",
      ].sort();
      maybeFlushVocabSync(ns, guards);
      out.push({
        label: `UI upgrade_vocabulary_to_phrase(card=${col3} -> span ${col2}..=${col3} "W2 W3")`,
        state: ns,
      });
    }

    // 3. UI: Delete existing card on Transcript A
    for (const card of s.uiCards) {
      const removalToken = guards.spanRemovalMatchesOverlap
        ? { start: card.start, end: card.end }
        : { start: card.start, end: card.start };
      const alreadyInFlight =
        guards.deleteDeduplicatesInFlight &&
        s.inFlightRemoval !== null &&
        sameSpan(s.inFlightRemoval, removalToken);
      const alreadyQueued = s.pendingRemovals.some((rem) =>
        sameSpan(rem, removalToken)
      );
      if (!alreadyQueued && !alreadyInFlight) {
        const ns = cloneState(s);
        ns.pendingRemovals.push(removalToken);
        ns.intentWordsA = ns.intentWordsA.filter((w) => w !== card.word);
        maybeFlushVocabSync(ns, guards);
        out.push({
          label: `UI delete_vocabulary(row=0, span=${fmtSpan(removalToken)}, "${card.word}")`,
          state: ns,
        });
      }
    }

    // 4. UI: Commit word merge on span 0..=1 (at most once)
    const canCommitEdit =
      !s.mergeStarted &&
      !s.savingDoc &&
      (!guards.editBlocksWhileVocabInFlight || !s.inFlight);

    if (canCommitEdit) {
      const ns = cloneState(s);
      ns.mergeStarted = true;
      ns.savingDoc = true;
      ns.editTask = { phase: "queued", savedVocab: null };
      out.push({
        label: `UI commit_word_edit(merge span 0..=1 -> "W01")`,
        state: ns,
      });
    }

    // 5. UI: Switch from Transcript A to Transcript B (at most once, blocked when savingDoc)
    if (!s.switchedToB && !s.savingDoc) {
      const ns = cloneState(s);
      ns.switchedToB = true;
      ns.activeDoc = "B";
      ns.generation += 1;
      ns.inFlight = false;
      ns.inFlightRemoval = null;
      ns.pendingRemovals = [];
      ns.uiCards = ns.diskVocabB.map((c) => ({ ...c, persisted: true }));
      ns.vocabError = false;
      out.push({
        label: `UI switch_transcript(A -> B) [SyncState::reset]`,
        state: ns,
      });
    }
  }

  // 6. Disk: Run queued Entry::update_vocabulary under .rename.lock
  if (s.vocabTask && s.vocabTask.phase === "queued") {
    const ns = cloneState(s);
    const task = ns.vocabTask;
    const diskList = task.doc === "A" ? ns.diskVocabA : ns.diskVocabB;
    const saved = diskList
      .filter((item) => !matchesRemoval(item, task.removed, guards))
      .map((item) => ({ ...item }));

    for (const incoming of task.pending) {
      if (matchesRemoval(incoming, task.removed, guards)) continue;
      if (saved.some((existing) => sameCard(existing, incoming))) continue;
      let replaced = false;
      let idx = 0;
      while (idx < saved.length) {
        if (spansOverlap(saved[idx], incoming)) {
          if (!replaced) {
            saved[idx] = { ...incoming };
            replaced = true;
            idx += 1;
          } else {
            saved.splice(idx, 1);
          }
        } else {
          idx += 1;
        }
      }
      if (!replaced) {
        saved.push({ ...incoming });
      }
    }

    if (task.doc === "A") ns.diskVocabA = saved;
    else ns.diskVocabB = saved;
    task.phase = "done";
    task.result = saved.map((c) => ({ ...c }));
    out.push({
      label: `Disk Entry::update_vocabulary(doc=${task.doc}, pending=[${task.pending
        .map((c) => `${fmtSpan(c)}:${c.word}`)
        .join(",")}], removed=${task.removed ? fmtSpan(task.removed) : "None"})`,
      state: ns,
    });
  }

  // 7. Disk: Run queued Entry::save_edits under .rename.lock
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

  // 8. UI: Deliver finished VocabTask (finish_vocabulary_sync)
  if (s.vocabTask && s.vocabTask.phase === "done") {
    const ns = cloneState(s);
    const task = ns.vocabTask;
    ns.vocabTask = null;
    const stale =
      guards.finishSyncChecksGeneration && task.gen !== ns.generation;
    if (!stale) {
      ns.inFlight = false;
      ns.inFlightRemoval = null;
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

  // 9. UI: Deliver finished EditTask (Message::EditStored)
  if (s.editTask && s.editTask.phase === "done") {
    const ns = cloneState(s);
    const savedVocab = ns.editTask.savedVocab;
    ns.editTask = null;
    ns.savingDoc = false;
    if (ns.activeDoc === "A") {
      ns.uiMergedA = true;
      const remappedCards = [];
      for (const card of ns.uiCards) {
        const next = remapSpanAfterMerge(card, guards);
        if (next !== null) {
          remappedCards.push({ ...card, start: next.start, end: next.end });
        }
      }
      ns.uiCards = remappedCards;
      if (guards.applyMergeRemapsPendingRemovals) {
        const remappedRemovals = [];
        for (const rem of ns.pendingRemovals) {
          const next = remapRemovalAfterMerge(rem, guards);
          if (next !== null) remappedRemovals.push(next);
        }
        ns.pendingRemovals = remappedRemovals;
      }
      if (guards.mergeBumpsVocabGeneration) {
        ns.generation += 1;
        ns.inFlight = false;
        ns.inFlightRemoval = null;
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
  const findingsByInvariant = new Map();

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

    if (node.trace.length >= 11) continue;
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
    inFlightRemoval: null,
    savingDoc: false,
    vocabError: false,
    uiMergedA: false,
    pendingRemovals: [],
    diskMergedA: false,
    diskVocabB: [],
    vocabTask: null,
    editTask: null,
    mergeStarted: false,
    phraseUpgraded: false,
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
          { start: 2, end: 2, word: "W2", persisted: true },
          { start: 3, end: 3, word: "W3", persisted: true },
        ],
        diskVocabA: [
          { start: 2, end: 2, word: "W2" },
          { start: 3, end: 3, word: "W3" },
        ],
        intentWordsA: ["W2", "W3"],
      },
    },
  ];
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------
const guards = extractCodeGuards();
const drift = checkGitSyncDrift();
const startMs = Date.now();
const result = runModelCheck(guards, makeInitialConfigs());
const elapsedMs = Date.now() - startMs;

const report = {
  tool: "listenfolio-vocab-merge-bfs-model-checker/2",
  mode: "code-truth",
  git: drift,
  guards,
  bounds: {
    transcriptA:
      "4 words [W0,W1,W2,W3], leftward phrase upgrade W3 -> 2..=3 'W2 W3', merge span 0..=1 -> [W01,W2,W3]",
    transcriptB: "4 words [B0,B1,B2,B3], switchable once",
    maxTraceDepth: 11,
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
    console.log(
      `RESULT: PASS (all 3 safety invariants hold across every reachable interleaving in scope).`
    );
  } else {
    console.log(`RESULT: FAIL (${report.findings.length} invariant(s) violated):`);
    for (const f of report.findings) {
      console.log(
        `\n[VIOLATION] ${f.invariant} (shortest path: ${f.steps} steps, scenario: ${f.scenario})`
      );
      console.log(`  Why: ${f.detail}`);
      console.log(`  Shortest counterexample:`);
      f.trace.forEach((step, idx) => {
        console.log(`    ${idx}. ${step}`);
      });
    }
  }
}

process.exit(report.passed ? 0 : 1);
