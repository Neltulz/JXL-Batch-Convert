# JXL Batch Convert

Convert batches of images to **JPEG XL (.jxl)** on Windows, with lossless and smaller-file options, thumbnail previews, and support for high-quality HDR AVIF images.

## Getting started

**Requires 64-bit Windows.**

If you have a Windows build of the app, open `jxl-batch-convert.exe`.

If you downloaded this repository, complete the [one-time setup](app/docs/development.md#getting-started), then double-click [Run-JXL.cmd](Run-JXL.cmd). Keep its terminal window open while using the app.

## Convert your images

1. Click **Add images** or drag images into **Files to convert**.
2. Choose an encoding preset.
3. Choose where to save the converted files and what to do if an output file already exists.
4. Click **Start conversion**. Progress and results appear in the conversion log.

You can remove individual images before converting or stop a running batch. Source images are preserved, and failed or cancelled conversions do not replace existing output files.

## Choose your quality

| Option                         | What it does                                                                                                                           |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------- |
| **HDR · lossless pixels**      | Keeps the decoded image pixels unchanged. A good starting point when preserving quality matters most.                                  |
| **HDR · compact (lossy d0.5)** | Allows some image changes to aim for smaller files while retaining supported HDR and high bit depth.                                   |
| **Custom settings**            | Adjust Distance, Effort and the number of images converted at once. Distance 0 is lossless; higher distances allow more image changes. |

Lossless conversion preserves the image as it is decoded today; it cannot restore detail already lost when the original image was compressed. A converted JXL may be larger than an already-compressed AVIF or another input file.

## Supported images

Common inputs include **AVIF, JXL, PNG, JPEG, WebP, TIFF, BMP and HEIC/HEIF**. The app also accepts GIF, JPEG 2000, Photoshop files, icons and several other image formats. Existing JXL files can be added for re-encoding.

Some formats have limitations. Animated AVIF, many multi-page images, some HDR HEIC files and images using HDR gain maps are not supported. Camera RAW, SVG and PDF files are not accepted. See the [format details](app/docs/development.md#supported-inputs) for the full list and restrictions.

## HDR and high bit depth

Supported HDR AVIF images keep their HDR information and high precision in the converted JXL. **A 10-bit or 12-bit AVIF is saved as a 16-bit JXL**; this is normal and preserves decoded precision.

HDR thumbnails are adjusted for ordinary displays so you can recognize the image. That preview adjustment does not change the converted image. Use an HDR-capable viewer and display to judge the HDR output.

Output filenames include detected HDR and high-bit-depth information, such as `photo (HDR-PQ 10bit).jxl`. The bit-depth label describes the **source image**, even when the saved JXL uses 16 bits. Some unusual HDR encodings and HDR metadata are not supported.

## Make the workspace comfortable

- Drag the panel dividers to resize the file queue and conversion log. The app remembers your preferred sizes and window position.
- On smaller windows, the file queue moves above the settings. On narrow windows, use the **Files to convert** and **Conversion log** buttons to reveal those panels.
- The queue's Add/Remove/Clear buttons stay visible while you scroll through files.
- Choose **View > Theme** for a light, dark or system-matched appearance.
- Use the small Clear and Reset buttons beside editable inputs to empty a field or restore its default.

## Need help?

- **The app will not start:** check the [setup instructions](app/docs/development.md#getting-started). The launcher explains missing requirements.
- **The encoder or previews are missing:** the repository's image tools may need installing. Follow the same setup guide.
- **Conversion is slow:** lower Effort for faster encoding. If memory use is high, reduce Parallel jobs.
- **A thumbnail is missing:** a format label appears instead. Check the conversion log for conversion errors; preview failure alone does not prevent conversion.
- **You need your settings:** the **File** menu can open the settings file or its folder and import saved settings.

## License

See [LICENSE](LICENSE) for the GNU GPL version 3 license text.
