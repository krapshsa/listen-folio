# Settings and preferences

Settings and preferences let a user toggle light/dark mode from the toolbar, open the Settings modal, switch tabs, change interface language and word-click radial style, and persist those choices in `data/config/`.

## Sub-features

- `theme-toggle` switches the live palette between light and dark mode and writes `data/config/theme`.
- `settings-open-close` opens the Settings modal from the toolbar or sidebar triggers and closes it with `Escape` or the close button.
- `settings-language` changes UI copy immediately across all panes and writes `data/config/locale`.
- `settings-radial-style` switches between labeled and compact radial styles and writes `data/config/radial-menu`.
- `settings-tabs` switches between General, Dictionary, Anki, Setup, and GPU acceleration panes.

## How to get to it (user POV)

- Click the theme icon button in the top-right toolbar.
- Click the menu (`≡`) settings button in the top-right toolbar (opens General tab).
- Click the `Setup` or `Accel` rows in the bottom-left sidebar footer (opens Setup or GPU acceleration tabs directly).
- Press `Escape` or click `×` (or the modal backdrop) to close Settings.

## Driving it with control-listenfolio.ps1

Preconditions:

- Baseline seeded session launched with `-Locale en -Theme light` and `doctor` reports `"healthy": true`.
- Proof folder `$proof` exists outside `$RunDir`.

- **Capture baseline light theme.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\01-light.png"`. Screenshot shows light surface (`sample_luma` > 220) and English labels (`New transcript`).
- **Toggle dark theme.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target toggle-theme -WaitMs 500` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\02-dark.png"`. Screenshot shows dark surface (`sample_luma` < 60).
- **Open Settings modal.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target open-settings -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\03-settings.png"`. Settings modal renders with `General` selected and `English` radio checked.
- **Change interface language to Japanese.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target settings-language-ja -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\04-settings-ja.png"`. Modal heading and labels switch immediately to Japanese (`設定`, `表示言語`).
- **Switch radial style to compact.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl click -Session $sess -Target settings-radial-compact -WaitMs 400`. The `Icons only` / compact radio card becomes selected.
- **Close Settings with Escape.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl keys -Session $sess -Keys Escape -WaitMs 400` then `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl screenshot -Session $sess -Out "$proof\05-closed.png"`. Settings modal disappears and main page shows Japanese labels.
- **Confirm disk persistence.** Run `powershell -NoProfile -ExecutionPolicy Bypass -File $ctrl state -Session $sess`. Output `config` contains `"theme": "dark"`, `"locale": "ja"`, and `"radial-menu": "compact"`.

## Gotchas

- Theme transitions animate over 240ms (`TRANSITION_DURATION`); wait at least 450–500ms after `toggle-theme` before capturing a screenshot so the final palette settles.
- Language and radial-style target coordinates assume the default `1140x780` window and unscrolled General settings pane.
- Opening Settings via the sidebar `Setup` or `Accel` rows lands on `Environment` or `Acceleration`, not `General`; click `settings-tab-general` first if testing General controls from those entry points.
