# JXL Batch Convert

Convert batches of images to **JPEG XL (.jxl)** on Windows. Choose your quality settings, pick where the converted files go, and see the results as the app works.

![JXL Batch Convert application](docs/images/jxl-batch-convert.webp)

The current version is a **prototype**. Some image formats, unusual files, and settings are not supported yet. If a file can't be converted, the app reports the problem and keeps the original.

## What is JPEG XL?

**JPEG XL** (usually saved as `.jxl`) is a newer image format designed for photos, artwork, and other images. It can make images take up less storage and transfer faster while keeping good visual quality. How much space you save depends on the image, its original format, and the settings you choose; a converted file can sometimes be larger.

- **Smaller files or exact pixels:** Choose lossy compression for smaller files, or lossless compression to preserve the image pixels exactly. Lossy conversion changes image data even when the difference is hard to see.
- **HDR and richer colors:** JPEG XL supports high dynamic range (HDR), wide color gamuts, and high bit depths. These can preserve more brightness and color detail in supported images and displays; converting an ordinary image does not turn it into HDR.
- **More than photos:** The format supports transparency and other features useful for graphics. Some existing JPEGs can also be stored in JPEG XL in a way that allows the original JPEG to be reconstructed exactly.

Compatibility is still uneven: some image viewers, editing apps, websites, and older browsers may not open JPEG XL files. Check that your favorite apps support `.jxl` before relying on it for sharing or long-term storage. This application's supported input types, metadata handling, and original-file protections are more limited than the JPEG XL format itself. Learn more from the [JPEG organization](https://jpeg.org/jpegxl/) and check [current browser support](https://caniuse.com/jpegxl).

## What it can do

- Convert many common image types, including JPEG, PNG, WebP, TIFF, AVIF, HEIC, and supported EXR files.
- Choose lossless or smaller-file settings, and adjust the output filenames.
- Skip, overwrite, or rename files when an output already exists.
- Preview supported images and review conversion results.
- Browse up to 20 previous conversion logs, including their batch summaries.
- Keep originals, or choose how eligible originals are handled after conversion.

When filename details are enabled, short tags describe the output: for example,
`[d1-5 e7 VD 8b] [sRGB-asm anim]` means distance 1.5, effort 7, VarDCT,
8-bit output, assumed sRGB, and animation. The animation label is included only
when animation is detected; disabling filename details omits these tags.

## Getting started

1. Add images or folders to **Files to convert**.
2. Choose your quality and output settings.
3. Click **Start conversion** and check the results in the conversion log.

By default, eligible originals and protected originals are moved to an `_JXLBC_Originals` subfolder after conversion. Original-file actions remain subject to verification and the configured size and protection rules; files that cannot be handled safely are retained for review. You can choose to keep originals instead. Recycled files are first placed in a staging folder; restoring one from the Recycle Bin returns it there.

### Retry an original file action

Open **Recovery** to review failed moves, recycling, or deletions. Saved actions survive later batches and restarts under the same Windows account. Select **Retry original…** and confirm the action. The app checks both files again and keeps the original destination and size rule without reconverting. A move never overwrites an existing file.

If a file is missing or changed, check its location and choose **Refresh original actions**. Interrupted actions may have already completed. Check the listed paths and any recycle staging records before dismissing them. Older records without verification evidence remain review-only.

## Installation

Download the Windows installer from the [Releases page](https://github.com/Neltulz/JXL-Batch-Convert/releases). New builds place the installer and checksum in the `installers` folder.

## Help and feedback

Use the app's **Help** menu to find updates, report a problem, or visit the project page. If the app won't open, use **JXL Batch Convert - Help** or **JXL Batch Convert - Website** in the Windows Start menu, or open `SUPPORT.txt` in the installation folder. You can also [report an issue or suggest an improvement on GitHub](https://github.com/Neltulz/JXL-Batch-Convert/issues/new/choose).

## Building from source

On Windows, install Node.js, Rust, the Windows C++ build tools, and the Tauri prerequisites. Run `npm ci`, then `npm run tools:install` to set up the image tools. Use `Run-JXL-Dev.cmd` to start the development version.

To build the production installer, run `node scripts/tauri.mjs build --config src-tauri/tauri.production.conf.json --bundles nsis --ci`. The installer and its checksum are placed in `installers`. See the [build notes](docs/tauri-migration.md) for installer setup and other prerequisites.
