import type { ImageMetadata, InputFile, Settings } from '../../../shared/types';
import type { TooltipContent } from '../components/ui/overlays/no-lag-tooltip';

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
  if (extension === '.exr') {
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
  } else if (['.psd', '.psb'].includes(extension)) {
    warning(
      'Layers',
      'Only the stored composite is converted; Photoshop layers and document data are not included in the JXL.'
    );
  } else if (extension === '.ico' || extension === '.cur') {
    warning('Images', 'Only the largest icon image is converted; other sizes are not included.');
    if (extension === '.cur') warning('Cursor', 'Cursor hotspot data is not preserved.');
  } else if (['.tif', '.tiff'].includes(extension)) {
    warning(
      'TIFF',
      'Multiple pages or frames are rejected; tags and extra channels require preservation review.'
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
    warning('TGA metadata', 'Extension and developer data may not be preserved.');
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
  if (metadata?.hasIcc)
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
