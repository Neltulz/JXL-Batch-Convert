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

Your source images are preserved. You can remove individual images from the queue or stop a running batch. Converted files can sometimes be larger than the originals.

## Formats and quality

Common inputs include **AVIF, JXL, PNG, JPEG, WebP, TIFF, BMP and HEIC/HEIF**, plus several other image formats. Some animated images and special HDR formats are unsupported.

Leave **Output bit depth** on **Auto** to preserve precision. Lowering it can cause visible banding; increasing it cannot restore missing detail. Supported HDR is handled automatically with every preset. HDR previews are adjusted for ordinary displays, while the converted files stay HDR. Use an HDR-capable viewer and display to judge the output.

## Make it comfortable

- Drag the panel dividers to resize the file queue and conversion log. Your layout is remembered.
- In narrow windows, use the **Files to convert** and **Conversion log** buttons to reveal those panels.
- Choose **View > Theme** for a light, dark or system appearance.
- If conversion is slow, lower **Effort**. If memory use is high, lower **Parallel jobs**.

For setup from source and technical details, see the [development guide](app/docs/development.md). To report a problem, [open an issue](https://github.com/Neltulz/JXL-Batch-Convert/issues).

## License

[GNU GPL version 3](LICENSE).
