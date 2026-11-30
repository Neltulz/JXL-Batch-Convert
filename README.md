# JXL Batch Convert

A Windows desktop app for batch conversion to JPEG XL, built with **Electron, Svelte 5 and TypeScript**. The current app replaces the original NW.js version and supports high-bit-depth HDR AVIF input.

## Getting started

Requirements: **Windows x64**, Node.js 22.12 or newer with npm/npx, and PowerShell 7 for downloading/extracting native tools.

From the repository root, install the project dependencies and image tools:

```powershell
.\app\pnpm.ps1 install --frozen-lockfile
.\app\pnpm.ps1 tools:install
```

Then double-click [Run-JXL.cmd](Run-JXL.cmd), or run:

```powershell
.\Run-JXL.ps1
```

The launchers start the development app with hot reload. Keep the terminal open while using it; Ctrl+C stops the development server. They work from any current directory. The CMD launcher prefers PowerShell 7 and falls back to Windows PowerShell; its execution-policy setting applies only to its child process.

Check local prerequisites without opening the app:

```powershell
.\Run-JXL.ps1 -Check
```

The project wrapper uses **pnpm 12.23.0** and a project-managed **Node.js 26.13.1** runtime. It does not install pnpm globally, change Corepack shims or alter system PATH. Other projects can keep their own versions. Use the included wrapper; the dependency store is local to `app/.pnpm-store/`. Exact dependency resolutions are recorded in `app/pnpm-lock.yaml`.

## Main features

- Add images through the file picker or drag-and-drop, including existing JXL files.
- File cards show a 3:2 thumbnail, filename, size/format/status and folder. Long names and paths have full-text tooltips. Remove files individually, remove the selected file or clear the queue.
- Thumbnail frames use centered cover cropping. Detected PQ/HLG HDR previews are tone-mapped to SDR sRGB; high bit depth alone does not trigger tone mapping. Failed previews retain a format placeholder.
- Lossless and lossy encoding presets, effort controls, progressive rendering, JPEG fallback and bounded parallel jobs.
- Output to each input folder, a subfolder or a chosen directory. Skip, overwrite, rename old output or choose a new output name. Source paths are protected from accidental replacement, including queued JXL inputs.
- Detected HDR and source precision of 10 bits/channel or more appear in output filenames independently of the optional encoding-settings suffix.
- Cancel active conversion safely. Partial files do not replace existing output. Clear log removes both messages and the completed/stopped batch summary.
- Custom draggable titlebar with package version, minimize/maximize/restore/close controls and native double-click maximize/restore behavior.
- Reusable menus, styled selects, input Clear/Reset actions, custom number steppers, dialogs, keyboard focus feedback and dark/light/system themes. Theme choices are under **View > Theme**.
- Window geometry and preferred panel sizes persist. Shared resize handles draw as 1px lines with wider 11px hit targets and support pointer/keyboard resizing.

### Responsive workspace

| Window width    | Layout                                                                         |
| --------------- | ------------------------------------------------------------------------------ |
| 1320px or wider | Files sidebar on the left, settings in the center, conversion log on the right |
| 900-1319px      | Files panel above settings, with the log on the right                          |
| Below 900px     | Files and Log buttons reveal drawers while settings fill the workspace         |

The file queue toolbar stays above the scrolling cards in every layout. Drag the queue divider to change its width or top-panel height; drag the log's left divider to change its width. Arrow keys resize a focused divider, Shift uses larger steps, Home/End reach its bounds and Escape cancels an active drag. Sizes clamp to the available window without overwriting preferred dimensions. The minimum window size is 480x500.

File/View/Help hover switching waits 250ms; recursive submenu opening waits 500ms. Clicks and keyboard activation are immediate. Menus support arrows, typeahead, Escape, F10 and Alt+F/V/H, and dismiss when clicking outside, including empty menu-bar space.

## Supported inputs

| Path                         | Formats                                                                                                            |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| Native codec input           | AVIF, JXL, PNG/APNG, JPEG/JFIF, GIF, PPM/PNM, PFM, PAM, PGX                                                        |
| Bundled ImageMagick decoding | WebP, TIFF, BMP/DIB, HEIC/HEIF, JPEG 2000, PSD/PSB, TGA, ICO/CUR, DDS, PCX, QOI, PBM/PGM, XBM/XPM, SGI, Sun Raster |

The general raster path uses a temporary 16-bit RGBA PNG. PSD/PSB uses the stored composite; ICO/CUR selects the largest icon. Other multi-page/animated raster inputs are rejected rather than silently discarding pages or frames. SVG/PDF and camera RAW files are not accepted.

Unprofiled wide-gamut/HDR HEIC and floating-point/high-range raster inputs need dedicated handling and are rejected where detected. The general decoder is not a universal HDR conversion route; directly encoded BT.2020 PQ/HLG AVIF uses the verified HDR pipeline below.

## HDR conversion and thumbnails

```text
AVIF -> libavif -> 16-bit RGB(A) PNG carrying ICC/CICP -> cjxl -> verified JXL
```

Conversion does not use an 8-bit intermediate or tone mapping. A 10-bit or 12-bit AVIF produces **16-bit JXL**, preserving decoded precision. The intermediate and output are checked for expected depth and HDR signaling before output is committed.

- **HDR - lossless pixels:** distance 0, effort 7 and two parallel jobs. Preserves decoded AVIF pixels exactly.
- **HDR - compact (lossy d0.5):** preserves HDR signaling/high precision while allowing pixel changes for compression.

Neither preset guarantees a smaller file than an already compressed AVIF. Lossless here means no additional pixel loss after AVIF decoding; chroma upsampling/YUV-to-RGB conversion cannot reconstruct a pre-AVIF original.

Output names describe detected **source** properties, for example `photo (HDR-PQ 10bit) (d0 e7).jxl`, `photo (HDR-HLG 12bit).jxl` or `scan (16bit).jxl`. Disabling the encoding-settings suffix retains image-property tags. Output collision policies apply to the final tagged names. Unknown metadata is not guessed; an inspection failure is logged and conversion can continue without tags.

Thumbnails use a separate, bounded display pipeline: source metadata inspection, a small 16-bit preview, libjxl tone mapping to a 203-nit SDR target, then 8-bit sRGB PNG output. This does not change conversion settings, source files or output JXLs. Embedded SDR profiles are converted before removal. Preview workers, queues, cache size, output size and process time are limited; large/unreadable images may use a placeholder.

Current limits:

- Animated AVIF and gain-map AVIF are rejected for conversion. Gain-map thumbnails are unsupported.
- Unspecified AVIF color metadata is rejected rather than guessed. CICP-based HDR conversion requires BT.2020 PQ/HLG; embedded ICC profiles use the codec's profile handling.
- HDR thumbnails require identifiable PQ/HLG signaling with supported primaries. ICC-only or unusual HDR encodings are not universally supported. Thumbnails are display previews, not color-critical proofs.
- Separate mastering-display/content-light metadata, dynamic HDR metadata and gain maps are not transferred to output.
- Large high-bit-depth images need temporary disk space and memory. Reduce parallel jobs when needed. Temporary conversion and preview files are cleaned up.

See [HDR thumbnail implementation](app/docs/hdr-thumbnails.md) for the color pipeline and tests.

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
.\app\pnpm.ps1 verify:hmr  # Terminal-only HMR verification; no GUI
.\app\pnpm.ps1 build       # Generate icon, check types and compile
.\app\pnpm.ps1 package     # Unpacked Windows application and package verification
.\app\pnpm.ps1 dist        # NSIS installer and portable executable
```

Install native tools before running codec tests; integration suites skip unsupported platforms or missing tools where configured. Tests generate fixtures in temporary directories and cover decoded pixel equality, PQ/HLG signaling, alpha, SDR thumbnail colors, source protection, settings, menus, controls and responsive layout.

The development-only component showcase is served at `/showcase.html` on the renderer URL printed by Vite. It needs no preload bridge and is excluded from production builds. The HMR check uses an isolated localhost port and removes its temporary source probe. Main changes restart Electron; preload changes reload the renderer.

Verification follows [AGENTS.md](AGENTS.md): use source, terminal output and automated tests. Actual titlebar dragging, native popup behavior, pointer geometry and visual layout require the user's manual check; agents must not control or capture the screen.

## Native tools and packaging

`tools:install` downloads pinned official releases, verifies SHA-256 hashes and backs up replaced local tools under `app/bin/backups/`. Tool definitions and checksums are tracked in [tool-releases.json](app/scripts/tool-releases.json).

| Tool                 | Bundled version | Purpose                                              |
| -------------------- | --------------- | ---------------------------------------------------- |
| libjxl               | 0.13.0          | JXL encoding, inspection and HDR thumbnail rendering |
| libavif              | 1.4.2           | AVIF decoding and test fixtures                      |
| ImageMagick Q16-HDRI | 7.1.2-36        | Additional image formats and thumbnail processing    |

Runtime packages include `cjxl`, `djxl`, `avifdec`, `jxlinfo`, portable ImageMagick and their notices. `avifenc` is used for development tests. Packages are unsigned unless signing is configured. `package` verifies archive contents, version consistency and native-tool hashes without launching a GUI.

Downloaded tools are ignored by Git; a fresh clone must run `tools:install`. Electron and pnpm remain project-local. Electron-builder settings are in [electron-builder.yml](app/electron-builder.yml).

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

See the [UI component guide](app/docs/ui-library.md) and [responsive workspace guide](app/docs/workspace-layout.md). Electron does not use the root NW.js runtime or local legacy build/portable folders; archived source remains available for reference.

## Version-control and license notes

Commit application sources, lockfiles, tool manifests, launchers, shared editor tasks and documentation. Dependencies, downloaded binaries/backups, compiled builds, packages, caches, logs and local settings are ignored. Generated conversion output is ignored; intentional JXL assets and test fixtures under `app/assets/` and `app/tests/fixtures/` remain trackable. The app icon is retained for development launches and regenerated from SVG by the build.

This repository does not currently contain a project `LICENSE` file. Third-party tools retain their own licenses and notices, which the tool installer includes. Choosing a project license is separate from those third-party notices.
