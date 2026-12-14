# Setup and development guide

This guide covers running from source, development tools, architecture, packaging and technical limitations. Commands assume the repository root unless stated otherwise. For everyday use, see the [main README](../../README.md).

## Getting started

Requirements: **Windows x64**, Node.js 22.12 or newer with npm/npx, and PowerShell 7 for downloading/extracting native tools.

Building the JPEG XR helper also requires Visual Studio C++ Build Tools with a Windows SDK. Installers include the compiled helper and require no compiler or additional codec installation.

From the repository root, install the project dependencies and image tools:

```powershell
.\app\pnpm.ps1 install --frozen-lockfile
.\app\pnpm.ps1 tools:install
```

Then double-click [Run-JXL.cmd](../../Run-JXL.cmd), or run:

```powershell
.\Run-JXL.ps1
```

The launchers start the development app with hot reload. Keep the terminal open while using it; Ctrl+C stops the development server. They work from any current directory. The CMD launcher prefers PowerShell 7 and falls back to Windows PowerShell; its execution-policy setting applies only to its child process.

Check local prerequisites without opening the app:

```powershell
.\Run-JXL.ps1 -Check
```

The project wrapper uses **pnpm 12.23.0** and a project-managed **Node.js 26.13.1** runtime. It does not install pnpm globally, change Corepack shims or alter system PATH. Other projects can keep their own versions. Use the included wrapper; the dependency store is local to `app/.pnpm-store/`. Exact dependency resolutions are recorded in `app/pnpm-lock.yaml`.

## Supported inputs

| Path                         | Formats                                                                                                            |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| Native codec input           | AVIF, JXL, PNG/APNG, JPEG/JFIF, GIF, PPM/PNM, PFM, PAM, PGX                                                        |
| Windows Imaging Component    | JPEG XR: JXR, WDP, HDP (dedicated bundled headless decoder) |
| OpenImageIO | Maya IFF: 8/16-bit RGB or RGBA, without Z or other extra channels |
| Bundled ImageMagick decoding | WebP, TIFF, BMP/DIB, HEIC/HEIF, JPEG 2000, PSD/PSB, TGA, ICO/CUR, DDS, PCX, QOI, PBM/PGM, XBM/XPM, SGI, Sun Raster |
| Additional native raster decoding | Farbfeld (.ff/.farbfeld), DCX, PICT (.pict/.pct), SIXEL (.six/.sixel), WBMP, OTB, MTV, Palm (.palm/.pdb), CALS (.cal/.cals), single-frame MNG; SGI (.rgb/.rgba/.bw) and Sun (.sun) aliases |

The general raster path uses a temporary 16-bit RGBA PNG. PSD/PSB uses the stored composite; ICO/CUR selects the largest icon. Other multi-page/animated raster inputs are rejected rather than silently discarding pages or frames. SVG/PDF and camera RAW files are not accepted.

Maya IFF uses a same-depth PNG intermediate and verifies its samples against the input. Lossless JXL output is decoded and compared against the IFF as well. Alpha and invisible RGB samples are retained and treated as unassociated; Z and unsupported channels are rejected. IFF often lacks a reliable color profile or alpha-association declaration, so the user must select an sRGB, linear-sRGB, or ACEScg interpretation before conversion. The original interpretation cannot be independently verified and IFF metadata may be omitted, so the original is kept. `IFF_TEST_SAMPLE` optionally runs an integration test against a local file without modifying it. OpenImageIO and its dependency notices are included with packaged builds.

Unprofiled wide-gamut/HDR HEIC and floating-point/high-range raster inputs need dedicated handling and are rejected where detected. The general decoder is not a universal HDR conversion route; directly encoded BT.2020 PQ/HLG AVIF uses the verified HDR pipeline below.

Other useful candidates remain excluded: Radiance HDR needs a dedicated floating-point/color/alpha pipeline; camera RAW needs explicit demosaicing and color choices; SVG/PDF/PS need secure rendering, size and page rules; XCF/ORA/KRA need explicit layer/composite handling. JNG was not added because the bundled decoder rejected the tested input under its security policy. No decoder policy was relaxed. New raster tests cover actual encode/decode, lossless decoded pixel equality, 16-bit Farbfeld/alpha, metadata inspection, source preservation, thumbnails, and multi-frame rejection.

## HDR conversion and thumbnails

OpenEXR supports single-part scanline RGB/RGBA channel groups with finite HALF/FLOAT samples and matching zero-origin image windows. Tagged linear sRGB, ACEScg, Rec.2020, and P3-D65 are supported; untagged files require an explicit interpretation. Additional channels require an explicit group selection and original preservation. Multipart, tiled and deep images, unsupported metadata and non-finite samples are rejected. A pinned native OpenEXR/libjxl helper verifies and converts associated floating-point alpha without silently dropping channels. RGB uses a float PFM intermediate; RGBA uses a lossless float JXL intermediate. Lossless float EXR requires effort 4 or higher and safe encoder predictors. Output precision, color metadata and alpha are verified before publication; originals are protected when source information may be omitted. Dependency notices are packaged in `openexr-licenses`.

JPEG XR has its own pipeline: Windows' WIC JPEG XR decoder → 16-bit RGBA PNG for integer sources, or float32 RGB PFM for floating/fixed-point sources → cjxl → depth/color verification. Original ICC profiles are retained. Unprofiled floating/fixed-point RGB uses linear sRGB/scRGB with 80-nit reference white; samples are not clamped to [0,1]. Auto produces 32-bit floating-point JXL from those inputs. Integer-depth overrides are rejected for floating/fixed-point JXR to prevent HDR clipping. Native source channel masks determine precision, including padded RGB formats.

The bundled cjxl can fail in Lossless/Modular mode on some float32 data (including signed extended-range captures). This produces a controlled error recommending a lossy VarDCT preset; the app never substitutes lossy settings for Lossless. Opaque floating-point RGB and integer RGB/gray up to 16 bits/channel are supported. Nonopaque floating-point alpha, CMYK/multichannel, multiple frames, non-finite samples, and integer precision above 16 bits are rejected. Source files are preserved. JXR previews use a separate temporary JXL → SDR display conversion and never change conversion samples.

`JXR_TEST_DIRECTORY` optionally enables a real-folder test in `tests/jxr.integration.test.ts`; it writes only to a temporary output directory and checks float32 signaling and decoded values outside [0,1]. Normal tests use tiny synthetic fixtures, including 8/16-bit SDR, alpha and float HDR, and verify decoded lossless equality.

```text
AVIF -> libavif -> 16-bit RGB(A) PNG carrying ICC/CICP -> cjxl -> verified JXL
```

Conversion does not use an 8-bit intermediate or tone mapping. With **Output bit depth: Auto**, a 10-bit or 12-bit AVIF produces **16-bit JXL**, preserving decoded precision. Explicit 8/10/12/16-bit choices use cjxl's `--override_bitdepth` for color channels, with the requested depth checked before committing output. Alpha retains its decoded precision. AVIF/raster output checks still require expected HDR signaling. Explicit choices force JPEG pixel encoding and disable lossless JPEG fallback, so transcoding cannot bypass the requested depth. Lowering depth quantizes decoded color samples even at distance 0; this does not tone-map HDR to SDR.

- **Default · d1.0 / e7:** the default quality/compression preset, using VarDCT. Supported HDR signaling and high precision are retained automatically, with lossy pixel changes.
- **Lossless:** distance 0, effort 7 and Modular encoding. Preserves decoded AVIF pixels exactly.

HDR detection and preservation are independent of the chosen preset. New/reset settings use Default; retired HDR preset names in saved/imported settings migrate to Lossless or Custom without changing encoding values or other preferences. No preset guarantees a smaller file than an already compressed AVIF. Lossless here means no additional pixel loss after AVIF decoding; chroma upsampling/YUV-to-RGB conversion cannot reconstruct a pre-AVIF original.

Output names describe detected **source** properties, for example `photo [HDR-PQ src-10bit] [d0 e7].jxl`, `photo [HDR-HLG src-12bit].jxl` or `scan [src-16bit].jxl`. Disabling the encoding-settings suffix retains image-property tags. Output collision policies apply to the final tagged names. Unknown metadata is not guessed; an inspection failure is logged and conversion can continue without tags.

Thumbnails use a separate, bounded display pipeline: source metadata inspection, a small 16-bit preview, libjxl tone mapping to a 203-nit SDR target, then 8-bit sRGB PNG output. This does not change conversion settings, source files or output JXLs. Embedded SDR profiles are converted before removal. Preview workers, queues, cache size, output size and process time are limited; large/unreadable images may use a placeholder.

JXR previews request WIC JPEG XR sub-resolution decoding via IWICBitmapSourceTransform, then resize at floating-point precision to at most 192x192 **before** writing the temporary PFM or tone-mapping JXL. The conversion route continues to use full-resolution samples. The queue uses up to four workers with one or two CPU threads per worker, reserving roughly half of available CPUs and retaining the existing cancellation, timeout and cache limits. No GPU dependency is introduced. A synthetic 3440x1440 HDR JXR benchmark measured approximately 730ms for the former route versus 140ms for the reduced route on the development machine; this is illustrative, not a timing guarantee. Set `JXR_THUMBNAIL_BENCHMARK` to a JXR file path and run `tests/jxr-thumbnails.integration.test.ts` with the verbose reporter to reproduce the comparison.

Current limits:

- Animated AVIF and gain-map AVIF are rejected for conversion. Gain-map thumbnails are unsupported.
- Unspecified AVIF color metadata is rejected rather than guessed. CICP-based HDR conversion requires BT.2020 PQ/HLG; embedded ICC profiles use the codec's profile handling.
- HDR thumbnails require identifiable PQ/HLG signaling with supported primaries. ICC-only or unusual HDR encodings are not universally supported. Thumbnails are display previews, not color-critical proofs.
- Separate mastering-display/content-light metadata, dynamic HDR metadata and gain maps are not transferred to output.
- Large high-bit-depth images need temporary disk space and memory. Reduce parallel jobs when needed. Temporary conversion and preview files are cleaned up.

See [HDR thumbnail implementation](../../app/docs/hdr-thumbnails.md) for the color pipeline and tests.

## Settings and persistence

Preferences live in `settings.json` under Electron's per-user application-data directory. The File menu opens that file or its folder. **Import settings...** accepts legacy NW.js JSON5 and current JSON settings. If an imported encoder path is stale, select `app/bin/cjxl.exe` through the File menu.

Window bounds/maximized state live separately in `window-state.json` and are written synchronously as native window events occur. Restored bounds are fitted to available monitor work areas; minimized bounds are not saved. The log width also has a validated renderer cache to cover a reload before its asynchronous settings save completes. Reset/import update that cache explicitly. Queue sidebar width and top-panel height are independent saved preferences.

## Development and verification

Run these from the repository root:

```powershell
.\app\pnpm.ps1 dev         # Development app with renderer HMR and main/preload watching
.\app\pnpm.ps1 check       # TypeScript and Svelte diagnostics
.\app\pnpm.ps1 lint:ui     # Formatting checks for UI code, component tests and guide
.\app\pnpm.ps1 test        # Service, IPC, component and real-codec tests
.\app\pnpm.ps1 test:ui     # In-memory DOM component tests only
.\app\pnpm.ps1 test:installer # Headless installer decision tests; requires Inno Setup
.\app\pnpm.ps1 verify:hmr  # Terminal-only HMR verification; no GUI
.\app\pnpm.ps1 build       # Generate icon, check types and compile
.\app\pnpm.ps1 package     # Unpacked Windows application and package verification
.\app\pnpm.ps1 dist        # NSIS installer and portable executable
```

Install native tools before running codec tests; integration suites skip unsupported platforms or missing tools where configured. Tests generate fixtures in temporary directories and cover decoded pixel equality, PQ/HLG signaling, alpha, SDR thumbnail colors, source protection, settings, menus, controls and responsive layout.

The development-only component showcase is served at `/showcase.html` on the renderer URL printed by Vite. It needs no preload bridge and is excluded from production builds. The HMR check uses an isolated localhost port and removes its temporary source probe. Main changes restart Electron; preload changes reload the renderer.

Verification follows [AGENTS.md](../../AGENTS.md): use source, terminal output and automated tests. Actual titlebar dragging, native popup behavior, pointer geometry and visual layout require the user's manual check; agents must not control or capture the screen.

## Native tools and packaging

`tools:install` downloads pinned official releases, verifies SHA-256 hashes and backs up replaced local tools under `app/bin/backups/`. Tool definitions and checksums are tracked in [tool-releases.json](../../app/scripts/tool-releases.json).

| Tool                 | Bundled version | Purpose                                              |
| -------------------- | --------------- | ---------------------------------------------------- |
| libjxl               | 0.13.0          | JXL encoding, inspection and HDR thumbnail rendering |
| libavif              | 1.4.2           | AVIF decoding and test fixtures                      |
| ImageMagick Q16-HDRI | 7.1.2-36        | Additional image formats and thumbnail processing    |

Runtime packages include `cjxl`, `djxl`, `avifdec`, `jxlinfo`, portable ImageMagick and their notices. `avifenc` is used for development tests. Packages are unsigned unless signing is configured. `package` verifies archive contents, version consistency and native-tool hashes without launching a GUI.

Downloaded tools are ignored by Git; a fresh clone must run `tools:install`. Electron and pnpm remain project-local. Electron-builder settings are in [electron-builder.yml](../../app/electron-builder.yml).

## Build the Inno Setup installer

Install Inno Setup 6.3 or newer, then run from the repository root:

```powershell
.\app\pnpm.ps1 dist:inno
```

The command builds production assets, packages the Electron app and native tools, verifies package contents, then compiles `app/installer/jxl-batch-convert.iss`. It uses the version in `app/package.json`. If ISCC is outside the standard install directories/PATH, set `INNO_SETUP_COMPILER` to its full path.

The current build produces these files in `app/release/` (publish only when requested):

- `JXL-Batch-Convert-0.2.1-windows-x64-setup.exe`
- `JXL-Batch-Convert-0.2.1-windows-x64-setup.exe.sha256.txt`

The checksum file contains the installer SHA-256 and filename. Before future releases, update the package version and README download links/tag together. Artifacts remain ignored by Git. This build is unsigned. The installer installs per-user without elevation, creates a Start menu shortcut and offers an optional desktop shortcut. It does not delete user settings on uninstall or automatically launch the app. The existing NSIS/portable build command remains available separately.

The Inno upgrade path reads only this product's stable `_is1` uninstall key, across current-user/machine and 32/64-bit registry views, deduplicating mirrored paths. On Install, Yes runs the registered Inno uninstaller and waits; No keeps the normal in-place upgrade; Cancel stops before file changes. Missing uninstallers, unsuccessful exits, remaining registration or newly queued restart operations block installation with an explanation. Machine-wide uninstallers can request Windows UAC elevation. Silent setup defaults to preserving the installation rather than initiating an uninstall.

Before any uninstall, and again before installation, a WMI query checks only the two known packaged executable names. Running copies require the user to finish conversions and close them, with Retry/Cancel. Detection errors fail closed. Setup does not kill the app. Portable copies are not treated as registered installations, but a running copy with a known executable name also blocks replacement.

The optional **Delete saved conversion settings and window position** task is shown only when saved files exist, and uses `unchecked checkedonce` so a previous reset selection is not inherited on later upgrades. After successful preparation, it deletes only `settings.json` and `window-state.json` in the current user's `%APPDATA%\JXL Batch Convert` and `%APPDATA%\jxl-batch-convert` directories. It never recursively deletes a profile directory, image/output folder, Chromium cache or imported settings backup. A settings reset is not required for normal upgrades.

`test:installer` compiles the production script without the payload (does not run it), then executes a silent test harness that exits from InitializeSetup before installing anything. Registry access, process queries, prompts and uninstall execution are mocked. Seventeen scenarios cover fresh installs, all registry scopes/views, deduplication, declines/cancellation, missing files, launch/uninstall failures, restart requirements, running processes and a process starting during the confirmation prompt. Real installed-app removal, UAC prompts, WMI integration and optional configuration deletion require manual verification: run the new installer over an old Inno install, test Retry while the app is open, test Yes/No/Cancel, and verify settings are retained by default and reset only when selected. Do not use screen control or captures for this verification.

## Project structure

```text
Run-JXL.cmd / Run-JXL.ps1   Root launchers
app/
  src/
    main/
      conversion/         Encoding, scheduling, metadata, temporary files and output handling
      previews/           Bounded thumbnail workers, color inspection and SDR rendering
      files/              Catalog-authorized input identities
      ipc/                Validated requests and sender checks
      settings/           Persistence and legacy import
      window/             Window lifecycle, geometry and native controls
    preload/              Sandboxed, typed bridge
    renderer/src/
      components/
        files/            Thumbnail cards and resizable queue
        menu/             Canonical menu primitives
        ui/               Shared controls, overlays, feedback and layout components
        workspace/        Responsive layout composition
      lib/                UI state, service adapters, resizing and layout helpers
    shared/               Types, channels, defaults, presets and validation
  assets/                 Source icon artwork
  docs/                   UI library, workspace and thumbnail guides
  scripts/                Tool setup, icon generation and verification
  tests/                  Terminal and in-memory DOM tests
  legacy/nwjs/            Archived original source for reference
  bin/                    Downloaded tools and backups (ignored)
  out/                    Compiled application (ignored)
  release/                Installers and unpacked packages (ignored)
```

The renderer has no direct Node.js/Electron access. Filesystem access and native processes stay in the main process. IPC exposes named, typed operations with payload/sender validation and cleanup functions for event subscriptions. Thumbnails accept only catalog IDs, not arbitrary paths. Camera/microphone and other application permission requests are denied.

Original-folder destinations reached through a junction are conservatively blocked, including cross-volume junctions. If copying already succeeded, both the source and preserved copy remain for recovery review; source removal is never resumed automatically.

See the [UI component guide](../../app/docs/ui-library.md) and [responsive workspace guide](../../app/docs/workspace-layout.md). Electron does not use the root NW.js runtime or local legacy build/portable folders; archived source remains available for reference.

## Version-control and license notes

Commit application sources, lockfiles, tool manifests, launchers, shared editor tasks and documentation. Dependencies, downloaded binaries/backups, compiled builds, packages, caches, logs and local settings are ignored. Generated conversion output is ignored; intentional JXL assets and test fixtures under `app/assets/` and `app/tests/fixtures/` remain trackable. The app icon is retained for development launches and regenerated from SVG by the build.

See [LICENSE](../../LICENSE) for the project's GNU GPL version 3 license text. Third-party tools retain their own licenses and notices, which the tool installer includes.
