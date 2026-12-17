# Offline Audio-Aligned Corpus (`testdata/`)

Real-world audio transcripts and ASR evaluation outputs are stored offline under `/testdata/` (ignored by Git) so copyrighted media and large fixtures stay out of public source control while remaining replayable for post-processing regression tests.

## Directory Layout

```text
testdata/
├── cases/
│   └── <case-slug>/
│       ├── meta.json             # Title, source URL, TranscriptionHints, user_context, model, origin
│       ├── raw_transcript.json   # Input Transcript (pre-refine for live dumps, or archived transcript)
│       ├── corrected.json        # Expected post-processed Transcript snapshot
│       ├── refine_report.json    # Expected RefineChange list (human-readable diff)
│       ├── expected.json         # Optional curated assertions (must_contain / must_apply / must_not_apply)
│       └── audio.mp3             # Optional offline audio archive (not required by tests)
├── models/
│   └── en-3gram.bin              # Self-contained English 3-gram scorer for reproducible minimal-pair fixes
└── raw_crispasr/                 # Raw CrispASR CLI JSON outputs from past benchmarks
```

## Reproducing on Another Machine (or Handing Off to an AI Agent)

To reproduce the exact offline regression suite on another computer:

1. Check out the repository and ensure Windows build prerequisites are installed ([docs/BUILDING.md](BUILDING.md)).
2. Copy the offline `testdata/` folder into the repository root (`<repo>\testdata\`), **or** keep it anywhere else and set `$env:LISTENFOLIO_CORPUS_DIR` to that folder path.
   - Keeping `testdata/models/en-3gram.bin` inside `testdata/` makes the corpus 100% self-contained so 3-gram minimal-pair rules produce identical results without launching the app first.
3. Run the offline regression test:

```powershell
cargo test -p listenfolio-transcription --test offline_corpus --locked -- --ignored --nocapture
```

Confirm the output starts with `Loaded English 3-gram scorer: ...\en-3gram.bin` and ends with `test replay_offline_corpus ... ok`.

If you stored `testdata/` outside the repo:

```powershell
$env:LISTENFOLIO_CORPUS_DIR = "D:\backup\testdata"
cargo test -p listenfolio-transcription --test offline_corpus --locked -- --ignored --nocapture
Remove-Item Env:LISTENFOLIO_CORPUS_DIR
```

## Running & Updating Offline Regression Tests

Normal `cargo test` skips the offline corpus so CI and clean clones never depend on it.

```powershell
# Replay all cases under testdata/cases/
cargo test -p listenfolio-transcription --test offline_corpus --locked -- --ignored --nocapture

# Replay a single case by case-insensitive substring match
$env:LISTENFOLIO_CORPUS_CASE = "fancyrys"
cargo test -p listenfolio-transcription --test offline_corpus --locked -- --ignored --nocapture
Remove-Item Env:LISTENFOLIO_CORPUS_CASE

# Update corrected.json & refine_report.json snapshots ONLY after reviewing intentional diffs
$env:LISTENFOLIO_UPDATE_CORPUS = "1"
cargo test -p listenfolio-transcription --test offline_corpus --locked -- --ignored --nocapture
Remove-Item Env:LISTENFOLIO_UPDATE_CORPUS
```

The runner automatically loads `en-3gram.bin` from (in priority order):
1. `$env:LISTENFOLIO_NGRAM_PATH`
2. `<corpus>/models/en-3gram.bin`
3. `<corpus>/en-3gram.bin`
4. `target/release/data/models/en-3gram.bin`

### Optional Curated Assertions (`expected.json`)

Place an optional `expected.json` inside any `testdata/cases/<case-slug>/` folder to lock in must-fix and must-not-corrupt rules independently of full snapshots:

```json
{
  "must_contain": ["IRyS", "hololive"],
  "must_not_contain": ["Whole Life"],
  "must_apply": [
    { "original": "Whole Life", "replacement": "hololive", "reason": "split_word_entity" }
  ],
  "must_not_apply": [
    { "original": "Anthropic", "replacement": "Entropic" }
  ],
  "max_changes": 50
}
```

## Automatically Capturing New Transcriptions

Set `LISTENFOLIO_DUMP_CORPUS` before launching `listenfolio.exe` to automatically save pre-refine `raw_transcript.json`, `meta.json`, `corrected.json`, and `refine_report.json` for every completed transcription:

```powershell
# Dump into ./testdata/cases/<slug>/
$env:LISTENFOLIO_DUMP_CORPUS = "1"
.\target\release\listenfolio.exe

# Or dump directly into an external offline folder
$env:LISTENFOLIO_DUMP_CORPUS = "D:\backup\listenfolio-testdata"
.\target\release\listenfolio.exe
```

## Importing Existing Saved History

To archive transcripts from a portable `target\release\data\transcripts` folder into `testdata/cases/`:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\import-testdata.ps1
# Add -IncludeAudio to also copy audio.mp3 files
```
