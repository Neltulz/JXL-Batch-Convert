# Arch Flatpak implementation guide

Use with [the scope and progress plan](plan_0002_arch_flatpak.md). This is an implementation guide, not a claim that Linux builds or conversions have been verified. Keep the Windows NSIS build and current Windows behavior intact. Work in small slices and record elapsed wall-clock time and working results in the plan.

## 1. Establish a baseline

Use an Arch Linux x86_64 environment with Rust, Node, Tauri's Linux prerequisites, `flatpak`, `flatpak-builder`, and an XDG Desktop Portal backend appropriate to the desktop. Check [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/) and [Arch's portal guide](https://wiki.archlinux.org/title/XDG_Desktop_Portal). Record actual versions and installation/build results; do not claim other architectures or distributions are tested.

On the existing Windows environment, record relevant results from `npm ci`, `npm run check`, `npm run test:ui`, `npm run test:rust`, and the README's NSIS build command. Preserve the existing Windows resource configuration and compare regression results as the port progresses. On Arch, start with the UI checks and this **diagnostic**, not a release build:

```sh
npm ci
npm run check
npm run test:ui
cargo check --manifest-path src-tauri/Cargo.toml --no-default-features --features experimental-batch
```

These commands are proposed and have not been run on Arch. Default Cargo features include IFF preview; handler registration and batch commands have Windows gates in [`lib.rs`](../../src-tauri/src/lib.rs). Batch-only compilation does not prove that the UI can invoke a working conversion. Diagnose and port actual missing paths; do not simply remove all `cfg(windows)` guards.

## 2. Make one conversion work safely

1. **Tools and settings:** Introduce platform-specific resource resolution for `cjxl`, `djxl`, `jxlinfo` and the helpers actually required by each format. Current startup and resource maps name `.exe` files. Bundle trusted Linux builds and licenses; invoke fixed backend-selected executables directly, never an arbitrary renderer-supplied command. Port settings read/write/import only as needed, including safe replacement; keep platform code separate.
2. **Access and commands:** Port the typed batch commands and [`file_picker.rs`](../../src-tauri/src/file_picker.rs) output-folder grant path. Bind operations to user-selected input/output locations; keep backend validation and sender checks. Test recursion, sidecar access, write permission and grant restoration/reselection after restart inside the sandbox. Do not assume a single-file grant covers siblings or that portal paths behave like local directories.
3. **Staging and publication:** Port [`output_transaction.rs`](../../src-tauri/src/output_transaction.rs), [`output_commit.rs`](../../src-tauri/src/output_commit.rs), and [`output_publish.rs`](../../src-tauri/src/output_publish.rs). Use same-filesystem, app-owned staging, directory-relative/no-follow operations and checked identities where supported. Protect source and stage identity and content against concurrent replacement or modification through verification and publication; an inode check followed by a rename alone is not a race-free guarantee. Publish with an atomic no-replace operation and verify its behavior on the actual portal/filesystem; handle collisions without overwriting. Treat post-publication uncertainty and interrupted recovery as review cases, and fail closed when required guarantees are unavailable. Device/inode metadata alone does not authorize deleting an original. Disable overwrite and original move/recycle/delete on Linux until their separate safety and recovery semantics are implemented and tested.
4. **Execution:** Port only the JPEG/PNG batch path first, then the other formats. Preserve validation, verification, bounded output, timeout and cancellation. [`process_runner.rs`](../../src-tauri/src/process_runner.rs) uses Windows job containment; its non-Windows path does not currently provide equivalent descendant cleanup or memory limits. Implement and test needed limits or reject paths that require them; don't assume killing the direct child is sufficient.
5. **Vertical slice:** Through the real batch path, select a folder, convert representative JPEG and PNG files to JXL, decode/inspect the outputs, report errors, and confirm originals remain unchanged. Run this in native Linux tests and again in the installed Flatpak. Then add formats one at a time using the matrix below.

Keep Linux-unavailable actions visibly disabled or clearly reported, including after loading saved Windows-origin settings. Keep privileged filesystem and process work in Rust, with explicit typed commands and event cleanup; do not give the renderer a general filesystem or shell bridge.

## 3. Format work

All Linux support is unverified. Reuse the existing validation and reference comparisons rather than inferring support from a decoder's presence. Record supported still/animated, alpha, bit-depth, color and metadata variants for each tested format; reject unsupported variants without damaging the original.

| Input | Starting points and work |
| --- | --- |
| JPEG/JPG, PNG | [`mixed_service.rs`](../../src-tauri/src/mixed_service.rs), [`pixel_conversion.rs`](../../src-tauri/src/pixel_conversion.rs): JPEG uses reconstruction or pixel mode according to settings; the PNG path covers restricted still sRGB inputs. Port the shared verification and publishing path first. Verify lossless pixels or JPEG reconstruction only where the existing mode promises it. |
| JPEG XL | PNG and JXL share a job; the JXL path re-encodes restricted still sRGB images. Test destination equal to input, existing output and preservation of the source. |
| AVIF | Port the Windows-gated AVIF job and `avifdec`; existing checks are restricted to single-frame, opaque SDR cases. Test accepted inputs and rejection of alpha, profiles, gain maps and unsupported bit depths. |
| WebP, HEIC | Port the gated jobs, ImageMagick where required, and Rust reference helpers in [`src/bin`](../../src-tauri/src/bin). Test an accepted still and unsupported metadata/animation; HEIC reference checks are limited to single 8-bit 4:4:4 sRGB images without alpha, profiles or transforms, with a size limit. |
| GIF | Port the gated GIF path. Its reference accepts a restricted single-frame opaque image; test still GIF and visibly reject unsupported animation, transparency and metadata, never silently flatten an animation. |

EXR, JPEG XR and IFF are later work, not release blockers. If a common format proves disproportionately costly, record the blocker and user-visible limitation at the time checkpoint instead of claiming support.

For each of JPEG, PNG, JPEG XL, AVIF, WebP, GIF and HEIC, record a passing representative fixture and an unsupported or malformed fixture, the result, tool versions and whether it ran in the installed Flatpak. Until then its status remains **unverified**.

## 4. Package and verify

Follow the [Tauri Flatpak guide](https://v2.tauri.app/distribute/flatpak/) for a manifest and an appropriate GNOME runtime/SDK and Rust/Node SDK extensions. Pin mutually compatible versions after checking this project's Node and Rust requirements. Build Linux codec dependencies and helpers within the SDK, install them under `/app`, include their licenses and verify their shared-library dependencies. Supply Linux desktop metadata and PNG/SVG icons. Use a platform-specific Tauri configuration and verify the merged resource map does **not** retain the Windows `.exe` entries; preserve the NSIS configuration.

Flatpak Builder normally builds without network access. Generate pinned Cargo/npm sources or caches for the manifest, then verify locked/offline builds. [`scripts/cargo.mjs`](../../scripts/cargo.mjs) and [`scripts/tauri.mjs`](../../scripts/tauri.mjs) set project-local Cargo paths, and [`.npmrc`](../../.npmrc) sets a local npm cache: adjust the build invocation or wrappers so supplied offline vendor/cache settings actually take effect. Avoid copying host Arch libraries or relying on host executables. Select the application ID consistently across the manifest, desktop file, icons and metadata; confirm ownership before publishing.

Use the minimum display and portal permissions needed for the workflow; avoid blanket home or network access without a demonstrated need. Check the [Flatpak sandbox documentation](https://docs.flatpak.org/en/latest/sandbox-permissions.html) and [FileChooser portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileChooser.html). Create a local Flatpak repository/install from the manifest using [Flatpak Builder](https://docs.flatpak.org/en/latest/flatpak-builder.html); record exact commands only after they succeed. Publishing to Flathub is separate future work.

## 5. Release checks

- On Arch and inside the installed Flatpak, run representative format fixtures, inspect/decode outputs, and compare pixels or reconstruction where promised. Include malformed inputs and unsupported variants.
- Exercise existing destination, inaccessible folder, nested input, symlink/replacement race, encoder failure, cancellation/timeout, restart and interrupted publication. Confirm originals and pre-existing output remain intact; uncertain recovery remains review-only. Test the actual portal mount and any filesystem where safe operations may fail.
- Verify process cleanup and any required resource limits. Check bundled executables and libraries resolve within the sandbox and the app works without host codec tools.
- Run relevant Windows tests and build the existing NSIS installer. Compare against the recorded baseline; do not treat prior failures as new regressions without evidence.
- Have the user manually check selection, progress, output and errors on Arch and report the result in writing. Repository rules prohibit screen capture, automation and launching the GUI without an explicit request. Publish only the formats and settings demonstrated by these checks.
