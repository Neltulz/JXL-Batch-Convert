# JXL Batch Convert

Convert batches of images to **JPEG XL (.jxl)** on Windows. Choose smaller files or lossless quality, preview your images, and keep supported HDR images in HDR.

## Download and install

**Requires 64-bit Windows.**

- [Download the Windows installer — v0.1.0 prerelease](https://github.com/Neltulz/JXL-Batch-Convert/releases/download/v0.1.0/JXL-Batch-Convert-0.1.0-windows-x64-setup.exe)
- [SHA-256 checksum (.txt)](https://github.com/Neltulz/JXL-Batch-Convert/releases/download/v0.1.0/JXL-Batch-Convert-0.1.0-windows-x64-setup.exe.sha256.txt) — optional download verification
- [Release notes and other versions](https://github.com/Neltulz/JXL-Batch-Convert/releases)

The download links become available when the v0.1.0 prerelease is published. Run the installer, then open **JXL Batch Convert** from the Start menu. Everything needed for conversion is included. This early release is unsigned, so Windows may show a publisher warning.

## Convert your images

1. Click **Add images** or drag images into **Files to convert**.
2. Start with **Default · d1.0 / e7**, or choose **Lossless** to avoid further image quality loss.
3. Choose where to save your files.
4. Click **Start conversion**. Progress and results appear in the conversion log.

Originals are kept by default. You can instead move successfully converted originals to a subfolder, send them to the Recycle Bin, or permanently delete them. Files with content that may be lost are protected by default and reviewed separately. The app checks the converted output and source identity before acting; you can also keep originals when the output is not smaller. Recycled originals are staged first, so restoring one from the Recycle Bin returns it to the staging folder shown by the app.

You can pause a batch, save and resume a queue, review results and retry failures. Output and moved-original names support configurable prefixes and suffixes. Converted files can sometimes be larger than the originals.

## Formats and quality

Common inputs include **AVIF, EXR, JXL, JXR (JPEG XR), PNG, JPEG, WebP, TIFF, BMP and HEIC/HEIF**, plus several other image formats. EXR support includes single-part scanline RGB or RGBA groups with finite HALF/FLOAT samples. Review additional channels and choose a supported linear color space when metadata is missing; original EXRs are protected when data or interpretation may be lost. Some animated images and special HDR formats are unsupported.

Leave **Output bit depth** on **Auto** to preserve precision. Lowering it can cause visible banding; increasing it cannot restore missing detail. Supported HDR is handled automatically with every preset. HDR previews are adjusted for ordinary displays, while the converted files stay HDR. Use an HDR-capable viewer and display to judge the output.

Version **0.2.0** adds JPEG XR (`.jxr`, `.wdp`, `.hdp`): integer images retain up to 16-bit precision and alpha; floating-point/scRGB images use 32-bit floating-point output with **Auto** depth. Use **Default** for HDR JXR. Some floating-point images cannot be encoded by the bundled encoder in Lossless/Modular mode; the conversion log explains this rather than silently changing quality. Transparent floating-point JXR is currently unsupported.

Version **0.2.1** adds Farbfeld, DCX, PICT, SIXEL, WBMP, OTB, MTV, Palm, CALS and single-frame MNG inputs, plus SGI/Sun extension aliases. Multi-frame DCX/MNG files are rejected rather than flattened. JXR thumbnails now decode at reduced resolution, with limits on CPU threads and concurrent preview jobs.

The Inno installer detects existing Inno installations and offers to uninstall them first or upgrade in place. It asks you to close a running copy before proceeding. Saved settings are kept by default; an unchecked option can delete saved conversion settings and window position for a fresh start. This is normally unnecessary.

## Make it comfortable

- Drag the panel dividers to resize the file queue and conversion log. Your layout is remembered.
- In narrow windows, use the **Files to convert** and **Conversion log** buttons to reveal those panels.
- Choose **View > Theme** for a light, dark or system appearance.
- Use Ctrl + plus/minus or Ctrl + mouse wheel to adjust zoom; Ctrl + 0 resets it.
- If conversion is slow, lower **Effort**. If memory use is high, lower **Jobs at once**.

For setup from source and technical details, see the [development guide](app/docs/development.md). To report a problem, [open an issue](https://github.com/Neltulz/JXL-Batch-Convert/issues).

## License

[GNU GPL version 3](LICENSE).
