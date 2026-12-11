# ListenFolio

- Use the project-local Rust Best Practices skill for Rust implementation and review.
- For desktop UI design and UX decisions about feature placement, navigation, or task flows, read [GPUI Kit Design Guides](skills/gpui-kit-design-guides/SKILL.md). Use the user's task, action scope, and frequency to decide which commands stay visible. Apply the design guidance through the project's existing GPUI components and palette. The unmodified guide is credited to [Longbridge GPUI Kit](https://github.com/longbridge/gpui-kit/tree/2092e1c24b8102203af92643f17c15a9798e2819/skills/gpui-kit-design-guides) under its included Apache license. The [design prose](https://gpui-kit.com/docs/design-guides) is also offered under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
- Check GPUI calls against the version in `Cargo.lock`, including the Windows behavior of window controls and file dialogs.
- Follow the [ListenFolio desktop design rules](DESIGN.md) for toolbar controls, icons, theme colors, and interaction states.
- Use [verify-listenfolio](.agents/skills/verify-listenfolio/SKILL.md) for end-to-end Windows desktop verification, and [verify-vocab-merge-protocol](.agents/skills/verify-vocab-merge-protocol/SKILL.md) when modifying vocabulary sync or word-merge logic.
- When upgrading dependencies (especially `whisper-rs`) or editing CMake/build scripts, read [TODO.md](TODO.md) for active upstream workarounds and removal checklists.
- On a fresh Windows machine, run `powershell -ExecutionPolicy Bypass -File .\scripts\check-windows-prereqs.ps1` and follow [docs/BUILDING.md](docs/BUILDING.md) to install and verify missing build prerequisites before compiling.
- After completing changes, run `cargo build --release --locked -p listenfolio` and verify the Windows release executable before handing off. For this workspace's local Windows release, keep `target/release/listenfolio-vulkan.exe` beside `target/release/listenfolio.exe` so the bundled Vulkan worker is available next to the app.

## Git Workflow

- Commit after every completed change. If follow-up discussion reveals a fix needs further improvement, commit the follow-up revision as a new commit instead of amending or overwriting the previous commit.
- After making a series of related commits (e.g. an initial change plus follow-up fixes), ask the user whether to squash those commits together.
- When pushing, by default finish committing all pending changes first, run `git pull origin <current-branch> --rebase`, and then `git push`.
