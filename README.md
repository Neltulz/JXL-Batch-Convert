# JXL Batch Convert

Convert batches of images to **JPEG XL (.jxl)** on Windows. Choose your quality settings, pick where the converted files go, and see the results as the app works.

![JXL Batch Convert application](docs/images/jxl-batch-convert.webp)

The current version is a **prototype**. Some image formats, unusual files, and settings are not supported yet. If a file can't be converted, the app reports the problem and keeps the original.

## What it can do

- Convert many common image types, including JPEG, PNG, WebP, TIFF, AVIF, HEIC, and supported EXR files.
- Choose lossless or smaller-file settings, and adjust the output filenames.
- Skip, overwrite, or rename files when an output already exists.
- Preview supported images and review conversion results.
- Keep originals, or choose how eligible originals are handled after conversion.

## Getting started

1. Add images or folders to **Files to convert**.
2. Choose your quality and output settings.
3. Click **Start conversion** and check the results in the conversion log.

By default, eligible originals and protected originals are moved to an `_JXLBC_Originals` subfolder after conversion. Original-file actions remain subject to verification and the configured size and protection rules; files that cannot be handled safely are retained for review. You can choose to keep originals instead. Recycled files are first placed in a staging folder; restoring one from the Recycle Bin returns it there.

### Retry an original file action

Open **Recovery** to review failed moves, recycling, or deletions. Saved actions survive later batches and restarts under the same Windows account. Select **Retry original…** and confirm the action. The app checks both files again and keeps the original destination and size rule without reconverting. A move never overwrites an existing file.

If a file is missing or changed, check its location and choose **Refresh original actions**. Interrupted actions may have already completed. Check the listed paths and any recycle staging records before dismissing them. Older records without verification evidence remain review-only.

## Installation

The Windows installer is created in the `installers` folder when you build the app. A public download will appear on the project's GitHub releases page when one is published.

## Building from source

On Windows, install Node.js, Rust, the Windows C++ build tools, and the Tauri prerequisites. Run `npm ci`, then `npm run tools:install` to set up the image tools. Use `Run-JXL-Dev.cmd` to start the development version.

To build the production installer, run `node scripts/tauri.mjs build --config src-tauri/tauri.production.conf.json --bundles nsis --ci`. The installer and its checksum are placed in `installers`. See the [build notes](docs/tauri-migration.md) for installer setup and other prerequisites.
