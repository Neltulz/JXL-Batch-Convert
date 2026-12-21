# Arch Linux Flatpak: focused plan

For implementation steps and verification, see the [implementation guide](arch-flatpak-implementation.md).

## Goal and scope

Keep the existing Windows application and installer working while adding a usable Flatpak tested on Arch Linux. Favor the shortest path to a working release over broad platform support or new infrastructure. EXR, JPEG XR and IFF are later work. Other distributions and Flathub publication are not initial release requirements.

The first milestone is a Flatpak on Arch that selects input and output folders, converts representative common images to JPEG XL, reports failures, and safely retains originals. The initial release aims to cover all common formats below; explicitly record and show any deferred format or variant. Do not silently discard animation or unsupported image data; report unsupported variants and keep the original. Original-file move, recycle and delete actions can remain unavailable on Linux until their safety is demonstrated.

## Format priorities

All Linux statuses are **unverified** until exercised in the installed Flatpak. Existing Windows support may have format, metadata and settings limitations; preserve its current behavior rather than assuming complete parity.

| Priority | Source format | Initial target |
| --- | --- | --- |
| First | JPEG/JPG, PNG | Representative still-image conversions; establish the end-to-end workflow. |
| Next | JPEG XL, AVIF, WebP, GIF, HEIC | Test representative inputs and document supported variants and limitations. Determine intended JPEG XL input behavior from the existing app. |
| Later | EXR, JPEG XR, IFF | Do not block the first release. |

GIF animation, transparency and metadata need particular attention: the current GIF path has restrictions. Never treat a first frame as a successful conversion of an animation without an explicit supported behavior.

## Shortest path

- [ ] Establish an Arch Linux build/test environment and capture a baseline for Windows tests and installer. The checked-in production configuration and README currently specify NSIS; preserve that workflow.
- [ ] Make the core Rust backend compile on Linux using focused platform-specific implementations. Keep typed IPC and filesystem work in the backend.
- [ ] Build Linux-native encoder/decoder tools and helpers, with pinned sources and licenses; resolve tool paths per platform. Do not rely on host Arch binaries inside the Flatpak.
- [ ] Implement and test safe output staging and publication on Linux. Preserve originals on errors, collisions or unsupported cases; keep unsafe original actions disabled.
- [ ] Build a minimal Flatpak with a suitable Tauri-compatible runtime, application metadata and icons. Test selected-folder access, recursive inputs and output writes through the sandbox; grant only the access the workflow needs.
- [ ] Run representative format fixtures, cancellation and collision/failure tests on Arch and inside the installed Flatpak. Run relevant Windows regression checks. Record actual supported variants, not assumptions.
- [ ] Have the user manually verify the desktop workflow on Arch and report the result in writing, consistent with repository screen-control rules. Document working build and install commands once verified.

Current blockers include Windows-only bundled `.exe` resources and helper builds, Windows-gated backend paths and command registration, and output publication that explicitly rejects non-Windows systems. Check Linux feature selection early without changing Windows defaults; common-format paths also contain platform gates. See [`lib.rs`](../../src-tauri/src/lib.rs), [`output_publish.rs`](../../src-tauri/src/output_publish.rs), and [`install-tools.mjs`](../../scripts/install-tools.mjs). Flatpak build steps run in a restricted environment, so plan for pinned, available build dependencies rather than assuming network access during builds.

## Time and progress

Log actual elapsed wall-clock time per work session, including research and waiting; do not sum parallel agent durations. Record what works, what is blocked, and the next concrete deliverable. Mark unknown time as unknown rather than estimating it. Reassess scope after a few hours if the first end-to-end conversion is not working; choose a smaller deliverable or surface the blocker instead of accumulating partial implementations. This is a checkpoint, not an unattended deadline.

| Date | Elapsed wall time | Working / outcome | Blocked or next |
| --- | --- | --- | --- |
| 2026-12-20 | About 1 minute, previous research session | Audited Windows dependencies and Flatpak requirements; no Linux implementation verified. | Establish Linux build and a safe JPEG/PNG conversion path. |
| 2026-12-20 | About 1 minute, planning session | Created and reviewed this plan; no Linux implementation verified. | Start the Arch build and first conversion milestone. |
| 2026-12-20 | About 2 minutes, guide research and review | Added implementation steps, format paths, packaging and release checks; no Linux build run. | Establish the Arch baseline and first safe conversion. |

## References

- [Tauri Flatpak guide](https://v2.tauri.app/distribute/flatpak/)
- [Flatpak sandbox permissions and portals](https://docs.flatpak.org/en/latest/sandbox-permissions.html)
- [Flatpak Builder reference](https://docs.flatpak.org/en/latest/flatpak-builder-command-reference.html)
