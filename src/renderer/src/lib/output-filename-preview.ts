import type { InputFile, Settings } from '../../../shared/types';
import { iffColorLabel } from '../../../shared/iff-color-label';

/** A preview of known settings; source metadata and fallback are resolved during conversion. */
export function outputFilenamePreview(settings: Settings, file?: InputFile): string {
  const originalName = file?.name.replace(/\.[^.]+$/, '') || 'image';
  const name = settings.stripFilenameBrackets ? originalName.replace(/\[[^\]]*\]/g, '').trim() : originalName;
  if (!name) return '(Filename would be empty)';
  const stem = `${settings.outputPrefix}${name}${settings.outputSuffix}`;
  if (!settings.appendNames) return `${stem}.jxl`;
  const jpeg = /\.(?:jpe?g|jpe|jfif)$/i.test(file?.name ?? '') && !settings.forceVardct && settings.outputBitDepth === 'auto';
  if (jpeg) return `${stem} [JPEG transcode e${settings.effort}].jxl`;
  const distance = file?.encodingOverrides?.distance ?? settings.distance;
  const effort = file?.encodingOverrides?.effort ?? settings.effort;
  const depth = file?.encodingOverrides?.outputBitDepth ?? settings.outputBitDepth;
  // Source precision is not available here. Avoid promising pixel-lossless
  // output when a fixed depth or transparency setting could change pixels.
  const mayChangePixels = (!file || /\.(?:png|jxl)$/i.test(file.name)) &&
    (depth !== 'auto' || settings.alphaDistance !== 0 || !settings.keepInvisible);
  const parts = [distance === 0 && !mayChangePixels ? 'pixel lossless' : '', `d${String(distance).replace('.', '-')}`, `e${effort}`].filter(Boolean);
  if (settings.filenameMode) parts.push(distance === 0 || settings.mathMode === 'modular' ? 'modular' : 'VarDCT');
  if (settings.filenameBitDepth && depth !== 'auto' && depth != null) parts.push(`out-${depth}bit`);
  if (settings.filenameProgressive && settings.progressive) parts.push('prog');
  if (settings.filenameNoise && settings.noise && distance > 0 && settings.mathMode === 'vardct') parts.push(`noise${settings.noiseIso}`);
  const picked = file?.colorInterpretation;
  const iffColor = picked === 'srgb' || picked === 'linear-srgb' || picked === 'acescg' ? picked : settings.iffColor;
  const color = settings.filenameColor ? iffColorLabel(file?.path ?? '', iffColor) : '';
  if (color) parts.push(color);
  return `${stem} [${parts.join(' ')}].jxl`;
}
