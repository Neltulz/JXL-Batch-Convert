import type { FileDetails, InputFile } from '../../../shared/types';
import type { TooltipContent } from '../components/ui/overlays/no-lag-tooltip';
import { bytes } from './format';
import { validThumbnail } from './thumbnails';

/** Present only reported source properties; preview dimensions are never source dimensions. */
export function fileDetailsTooltip(
  file: InputFile,
  details: FileDetails | undefined,
  loading: boolean,
  statusReason?: string
): TooltipContent {
  const metadata = details?.metadata ?? {};
  const alpha = metadata.alphaChannel ?? file.alphaChannel;
  const unknown = 'Not reported';
  const rows = [
    {
      label: 'Dimensions',
      value:
        metadata.width && metadata.height
          ? `${metadata.width.toLocaleString()} × ${metadata.height.toLocaleString()} px`
          : unknown
    },
    {
      label: 'Bit depth',
      value: metadata.bitDepth ? `${metadata.bitDepth}-bit per channel` : unknown
    },
    { label: 'Color space', value: metadata.colorSpace || unknown },
    { label: 'Channels', value: metadata.channels ? String(metadata.channels) : unknown },
    {
      label: 'Alpha channel',
      value: alpha === 'present' ? 'Present' : alpha === 'none' ? 'None' : unknown
    },
    {
      label: 'ICC profile',
      value: metadata.hasIcc === true ? 'Embedded' : metadata.hasIcc === false ? 'None' : unknown
    }
  ];
  if (metadata.sampleType)
    rows.splice(2, 0, {
      label: 'Sample type',
      value: metadata.sampleType === 'floating-point' ? 'Floating point' : 'Integer'
    });
  if (metadata.hdr) rows.push({ label: 'Dynamic range', value: metadata.hdr });
  if (metadata.frameCount !== undefined)
    rows.push({ label: 'Animation', value: metadata.isAnimated || metadata.frameCount > 1
      ? `${metadata.frameCount.toLocaleString()} ${metadata.frameCount === 1 ? 'frame' : 'frames'}` : 'Still image' });
  else if (metadata.isAnimated !== undefined)
    rows.push({ label: 'Animation', value: metadata.isAnimated ? 'Animated' : 'Still image' });
  if (statusReason) rows.push({ label: 'Status', value: statusReason });
  if (loading) rows.push({ label: 'Image details', value: 'Loading…' });
  else if (details?.metadataError)
    rows.push({ label: 'Image details', value: details.metadataError });
  if (details?.previewError) rows.push({ label: 'Preview', value: details.previewError });
  return {
    heading: file.name,
    text: `${file.extension.replace(/^\./, '').toUpperCase()} · ${bytes(file.size)}`,
    rows,
    image: validThumbnail(details?.preview)
      ? {
          src: details.preview.dataUrl,
          width: details.preview.width,
          height: details.preview.height
        }
      : undefined,
    footer: file.path
  };
}
