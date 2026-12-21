import type { ImageMetadata, InputFile, Settings } from '../../../shared/types';
import type { TooltipContent } from '../components/ui/overlays/no-lag-tooltip';

// Keep in sync with the Tauri mixed-batch dispatcher. Discovery accepts more
// extensions so that users can see why a file cannot yet be converted.
export const stillExtensions: ReadonlySet<string> = new Set([
  '.ico', '.dib', '.psd', '.psb', '.jp2', '.j2k', '.j2c', '.jpc', '.pnm', '.pam', '.ppm', '.pbm', '.pgm'
]);
const convertibleExtensions = new Set([
  '.jpg', '.jpeg', '.jpe', '.jfif', '.png', '.jxl', '.bmp', '.gif', '.exr',
  '.iff', '.avif', '.webp', '.tga', '.icb', '.vda', '.vst', '.heic', '.heif', '.tif', '.tiff',
  '.jxr', '.wdp', '.hdp', ...stillExtensions
]);

export function isConvertibleFormat(extension: string): boolean {
  return convertibleExtensions.has(extension.toLowerCase());
}

/** Describe supported, known format limitations without claiming that rejected data is lost. */
export function fileWarnings(
  file: InputFile,
  metadata: ImageMetadata | undefined,
  settings: Settings | undefined
): { label: string; value: string }[] {
  const extension = file.extension.toLowerCase();
  const exrAssumeSrgb = file.colorInterpretation
    ? ['linear-srgb', 'acescg', 'linear-rec2020', 'linear-p3'].includes(file.colorInterpretation)
    : settings?.exrAssumeSrgb;
  const iffColor = file.colorInterpretation ?? settings?.iffColor;
  const outputBitDepth = file.encodingOverrides?.outputBitDepth ?? settings?.outputBitDepth;
  const rows: { label: string; value: string }[] = [];
  const warning = (label: string, value: string): void => {
    rows.push({ label, value });
  };
  if (!isConvertibleFormat(extension)) {
    warning('Unsupported format', 'This format cannot yet be converted by the Tauri app. The original will be kept.');
    return rows;
  }
  if (metadata?.isAnimated && ['.png', '.jxl', '.avif'].includes(extension)) {
    warning('Animation', 'Animated files in this format cannot yet be converted. The original will be kept.');
  }
  if (['.psd', '.psb'].includes(extension)) {
    warning('Layers', 'Only the saved composite is converted. Layers, masks and document metadata stay in the original, which is always kept.');
  } else if (['.jp2', '.j2k', '.j2c', '.jpc'].includes(extension)) {
    warning('JPEG 2000', 'Only a single unsigned grayscale or RGB image is supported. The original is kept.');
  } else if (extension === '.ico') {
    warning('Icon', 'Only a single uncompressed 32-bit bitmap is supported. Multi-size and PNG icons are rejected. The original is kept.');
  } else if (extension === '.dib') {
    warning('DIB', 'Only uncompressed bottom-up 24-bit DIB images with a 40-byte header are supported. The original is kept.');
  } else if (['.pnm', '.pbm', '.pgm', '.ppm', '.pam'].includes(extension)) {
    warning('Portable bitmap', 'Only one integer grayscale or RGB image is supported, with optional PAM alpha. The original is kept.');
  } else if (extension === '.exr') {
    warning(
      'EXR limits',
      'Supported single-part RGB and RGBA groups can be converted. Other channels are omitted only after review; the original is preserved. Unsupported layouts are rejected.'
    );
    if (settings && !exrAssumeSrgb)
      warning(
        'Color',
        'EXR without supported color metadata requires a source color choice; other unsupported color encodings are rejected.'
      );
    if (outputBitDepth !== undefined && outputBitDepth !== 'auto')
      warning(
        'Bit depth',
        'EXR requires Auto output bit depth; this file will be rejected with the current override.'
      );
  } else if (extension === '.iff') {
    warning(
      'IFF metadata',
      'IFF metadata and alpha association may not be preserved; the original is kept.'
    );
    if (iffColor === 'unknown' || iffColor === 'require-metadata')
      warning('Color', 'Review this file and choose its IFF source color before conversion.');
  } else if (['.tif', '.tiff'].includes(extension)) {
    warning(
      'TIFF',
      'Supported single-page RGB TIFFs keep their bit depth and embedded RGB profile. Descriptive tags stay in the original. Multiple pages and unsupported channel layouts are rejected.'
    );
  } else if (['.jxr', '.wdp', '.hdp'].includes(extension)) {
    warning(
      'JPEG XR',
      'Some channel layouts and floating-point alpha are unsupported; JPEG XR attributes may not be preserved.'
    );
    if (metadata?.requiresAutoBitDepth && outputBitDepth !== undefined && outputBitDepth !== 'auto')
      warning(
        'Bit depth',
        'Floating-point or fixed-point JPEG XR requires Auto output bit depth; this file will be rejected with the current override.'
      );
  } else if (['.tga', '.icb', '.vda', '.vst'].includes(extension)) {
    warning('TGA metadata', settings?.allowAssumedSrgbOriginalActions && settings.assumeUntaggedSrgb && settings.originalAction !== 'keep'
      ? 'Only simple, exactly verified TGA images without extension or developer data can qualify for original actions.'
      : 'Extension and developer data may not be preserved. The original is kept.');
  }
  if (stillExtensions.has(extension)) {
    if (metadata?.width && metadata.height && metadata.width * metadata.height > 64 * 1024 * 1024)
      warning('Image size', 'This image exceeds the 67 megapixel verification limit. The original will be kept.');
    if (metadata?.hasIcc)
      warning('Color profile', 'Embedded color profiles are unsupported for this format. The file will be rejected.');
    if (settings && !settings.assumeUntaggedSrgb)
      warning('Color', 'Conversion requires the untagged sRGB assumption.');
    if (outputBitDepth !== undefined && outputBitDepth !== 'auto' &&
      (outputBitDepth === 10 || outputBitDepth === 12 ||
        (metadata?.bitDepth && outputBitDepth !== (metadata.bitDepth <= 8 ? 8 : 16))))
      warning('Bit depth', 'Choose Auto or the matching 8-bit or 16-bit depth. This override will be rejected.');
    return rows;
  }
  if (
    settings &&
    extension !== '.exr' &&
    !metadata?.requiresAutoBitDepth &&
    metadata?.bitDepth &&
    outputBitDepth !== undefined &&
    outputBitDepth !== 'auto' &&
    outputBitDepth < metadata.bitDepth
  ) {
    warning(
      'Bit depth',
      `The selected output reduces precision from ${metadata.bitDepth} to ${outputBitDepth} bits per channel.`
    );
  }
  if (metadata?.hasIcc && !['.tif', '.tiff'].includes(extension))
    warning(
      'Color profile',
      'Embedded profile preservation is not verified byte for byte; review color and metadata in the output.'
    );
  const alpha = metadata?.alphaChannel ?? file.alphaChannel;
  if (settings && alpha === 'present' && extension !== '.iff') {
    if (settings.alphaDistance > 0)
      warning('Alpha', 'The selected alpha distance allows transparency values to change.');
    if (!settings.keepInvisible)
      warning('Invisible RGB', 'RGB values under fully transparent pixels may be discarded.');
  }
  return rows;
}

export function fileWarningTooltip(rows: { label: string; value: string }[]): TooltipContent {
  return {
    heading: 'Conversion warnings',
    text: 'Review these limitations for the current settings.',
    rows,
    tone: 'warning'
  };
}
