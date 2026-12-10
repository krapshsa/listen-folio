# History and transcript reading

History and transcript reading lets a user open a saved transcript from the sidebar, inspect timed paragraphs and review markers, toggle the vocabulary card drawer, open the Anki export dialog, and inspect the inline diagnostic log panel.

## Sub-features

- `history-open` opens a saved transcript from the sidebar list and loads its audio, paragraphs, and vocabulary cards.
- `vocabulary-drawer` displays saved cards for the active transcript and toggles open/closed from the toolbar.
- `anki-modal` opens the Anki export dialog from the vocabulary drawer and closes cleanly with `Escape`.
- `new-transcript-return` returns from an open transcript to the New transcript import page.
- `diagnostic-panel` toggles the bottom diagnostic log viewer from the sidebar footer.

## How to get to it (user POV)

- Click a transcript row in the left sidebar history list (`Sample Lecture`).
- Click the vocabulary drawer icon button in the top-right toolbar.
- Click `Export Anki…` in the vocabulary drawer header.
- Click `+ New transcript` at the top of the left sidebar.
- Click `Diagnostic log` at the bottom of the left sidebar.

## Driving it with control-listenfolio.ps1

Preconditions:

- Baseline seeded session launched with `-Seed -Locale en -Theme light` and `doctor` reports `"healthy": true`.
- `Sample Lecture` appears in the sidebar with 1 seeded vocabulary card (`audio`).

- **Open seeded transcript.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target history-first -WaitMs 800` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\01-transcript.png"`. Document heading reads `Sample Lecture`, shows both segments (`ListenFolio turns audio into studyable transcripts.` and `Click any word to seek.`), playback bar (`00:00 / 00:08`), and vocabulary drawer with card `1 audio`.
- **Open Anki export modal.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target vocabulary-export-anki -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\02-anki-modal.png"`. Anki export modal appears over the workspace.
- **Close Anki export modal.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl keys -Session $sess -Keys Escape -WaitMs 400`. Modal closes and transcript view remains intact.
- **Toggle vocabulary drawer off and on.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target toggle-vocabulary -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\03-vocab-hidden.png"`. The right-side vocabulary drawer collapses.
- **Toggle diagnostic log panel.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target terminal-toggle -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\04-diagnostics.png"`. Bottom diagnostic log panel appears showing startup log entries.
- **Return to New transcript page.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target new-task -WaitMs 400`. Main pane returns to `New transcript` drop zone and vocabulary toolbar toggle dims.

## Gotchas

- Opening a transcript loads `audio.mp3` asynchronously via `rodio`; allow at least 700–800ms before screenshotting so loading completes.
- Without downloaded offline dictionaries in the disposable `data/dictionaries/`, vocabulary cards still render with their word, timestamp seek button, and online dictionary links, plus a notice banner pointing to Dictionary settings. That is expected in a fresh offline staging directory.
- Audio playback verification on headless or muted systems may not emit audible sound; verify playback state via UI controls and logs rather than audio output.
