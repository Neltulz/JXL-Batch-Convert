import type { InputFile, Settings } from '../../../shared/types';
import { iffColorLabel } from '../../../shared/iff-color-label';
import { isConvertibleFormat } from './file-warnings';

const jpeg = /^\.(jpe?g|jpe|jfif)$/;
const eightBit = /^\.(tga|icb|vda|vst|bmp|gif)$/;

export function plannedStem(file: InputFile, s: Settings): string | undefined {
  const ext = file.extension.toLowerCase();
  if (!file.name.toLowerCase().endsWith(ext) || file.name.length <= ext.length) return;
  const stem = file.name.slice(0, -ext.length);
  // mixed_service uses with_extension directly for uncustomized non-PNG/JXL/JPEG jobs.
  const custom = s.outputMode !== 'original' || s.existingAction === 'rename-new' ||
    s.appendNames || s.outputPrefix || s.outputSuffix;
  if (!custom && ext !== '.png' && ext !== '.jxl' && !jpeg.test(ext)) return stem;
  return s.stripFilenameBrackets ? stem.replace(/\[[^\]]*\]/g, '').trim() : stem;
}

// Match mixed_output_plan::base_with_review_and_avif_depth. Never substitute
// guessed source precision or color labels for evidence from the backend.
export function plannedFilename(file: InputFile, s: Settings): string | undefined {
  const stem = plannedStem(file, s);
  if (!stem) return;
  const ext = file.extension.toLowerCase();
  const straight = ext === '.iff' && file.iffAlpha === 'straight';
  const name = s.outputPrefix + stem;
  if (!s.appendNames) {
    const custom = s.outputMode !== 'original' || s.outputPrefix || s.outputSuffix || s.existingAction === 'rename-new';
    return name + s.outputSuffix + (custom && straight ? ' [alpha-straight]' : '') + '.jxl';
  }
  // Animation is determined from source data by the backend during planning.
  if (ext === '.gif' || ext === '.webp') return;
  const overrides = ext === '.iff' || ext === '.exr' || jpeg.test(ext) ? file.encodingOverrides : undefined;
  const distance = overrides?.distance ?? s.distance;
  const effort = overrides?.effort ?? s.effort;
  const depth = straight ? 16 : overrides?.outputBitDepth ?? s.outputBitDepth;
  if (jpeg.test(ext) && !s.forceVardct && depth === 'auto')
    return name + s.outputSuffix + ' [JPEG transcode e' + effort + '].jxl';

  const header = ['.png', '.tif', '.tiff'].includes(ext);
  const variableDepth = header || ext === '.avif';
  if (header && s.filenameColor || variableDepth && s.filenameBitDepth) return;
  if (variableDepth && distance === 0 && depth !== 'auto' && depth < 16) return;

  const alphaChange = (ext === '.png' || ext === '.jxl') && (!s.keepInvisible || s.alphaDistance !== 0);
  const tag = [`d${String(distance).replace('.', '-')} e${effort}`];
  if (distance === 0 && !alphaChange) tag.unshift('pixel lossless');
  if (s.filenameMode) tag.push(distance === 0 || s.mathMode === 'modular' ? 'modular' : 'VD');
  const bits = depth === 'auto' && (eightBit.test(ext) || jpeg.test(ext)) ? 8 : depth;
  if (s.filenameBitDepth && bits !== 'auto') tag.push(`${bits}b`);
  if (s.filenameProgressive && s.progressive) tag.push('prog');
  if (s.filenameNoise && s.noise && distance > 0 && s.mathMode !== 'modular') tag.push(`noise${s.noiseIso}`);
  const labels: string[] = [];
  if (s.filenameColor) {
    if (ext === '.iff') {
      const color = file.colorInterpretation ?? s.iffColor;
      if (color === 'srgb' || color === 'linear-srgb' || color === 'acescg')
        tag.push(iffColorLabel(file.name, color)!);
    }
    if (ext === '.exr' && (file.colorInterpretation === 'linear-srgb' || !file.colorInterpretation && s.exrAssumeSrgb))
      labels.push('LsRGB');
    if ((eightBit.test(ext) || jpeg.test(ext) && s.forceVardct) && s.assumeUntaggedSrgb)
      labels.push('sRGB-asm');
  }
  if (straight) labels.push('alpha-straight');
  const properties = straight && s.filenameBitDepth ? ' [src-16bit]' : '';
  const extra = labels.length ? ` [${labels.join(' ')}]` : '';
  return `${name}${properties}${s.outputSuffix} [${tag.join(' ')}]${extra}.jxl`;
}

export function comparisonFilename(file: InputFile, s: Settings): string | undefined {
  const distance = (file.extension.toLowerCase() === '.iff' || file.extension.toLowerCase() === '.exr' || jpeg.test(file.extension.toLowerCase()))
    ? file.encodingOverrides?.distance ?? s.distance : s.distance;
  const depth = jpeg.test(file.extension.toLowerCase()) ? file.encodingOverrides?.outputBitDepth ?? s.outputBitDepth : s.outputBitDepth;
  if (!s.compareNearLossless || distance <= 0 ||
      (jpeg.test(file.extension.toLowerCase()) && !s.forceVardct && depth === 'auto')) return;
  const ext = file.extension.toLowerCase();
  const effort = ext === '.exr' || ext === '.avif' ? 4 : file.encodingOverrides?.effort ?? s.effort;
  return plannedFilename({ ...file, encodingOverrides: undefined }, {
    ...s, distance: 0, effort, outputBitDepth: 'auto', mathMode: 'modular',
    forceVardct: jpeg.test(ext) ? true : s.forceVardct,
    noise: false, keepInvisible: true, alphaDistance: 0
  });
}

export function jpegTranscodeComparisonFilename(file: InputFile, s: Settings): string | undefined {
  const distance = file.encodingOverrides?.distance ?? s.distance;
  const depth = file.encodingOverrides?.outputBitDepth ?? s.outputBitDepth;
  if (!s.compareJpegTranscode || !jpeg.test(file.extension.toLowerCase()) || distance <= 0 ||
      (!s.forceVardct && depth === 'auto')) return;
  return plannedFilename({ ...file, encodingOverrides: undefined }, {
    ...s, distance: 0, effort: 7, outputBitDepth: 'auto', forceVardct: false,
    mathMode: 'modular', noise: false, progressive: false
  });
}

export function duplicateOutputs(files: InputFile[], s: Settings): Set<string> {
  const duplicates = new Set<string>();
  if (s.existingAction === 'rename-new') return duplicates;
  const first = new Map<string, string>();
  for (const file of files) {
    if (!isConvertibleFormat(file.extension)) continue;
    const directory = s.outputMode === 'specific' ? file.relativeDirectory : file.directory;
    if (directory === undefined || (!directory && s.outputMode !== 'specific')) continue;
    const folder = directory.split(/[\\/]+/).filter(part => part && part !== '.').join('/');
    const names = [plannedFilename(file, s), comparisonFilename(file, s), jpegTranscodeComparisonFilename(file, s)];
    const distance = jpeg.test(file.extension.toLowerCase()) ? file.encodingOverrides?.distance ?? s.distance : s.distance;
    const depth = jpeg.test(file.extension.toLowerCase()) ? file.encodingOverrides?.outputBitDepth ?? s.outputBitDepth : s.outputBitDepth;
    // Replacement admission also reserves the lossless transcode fallback.
    if ((s.existingAction === 'overwrite' || s.existingAction === 'rename-old') &&
        !(distance > 0 && (s.compareNearLossless || s.compareJpegTranscode)) &&
        jpeg.test(file.extension.toLowerCase()) && s.jpegFallback && s.forceVardct &&
        (distance > 0 || s.preset === 'lossless') && depth === 'auto') {
      names.push(plannedFilename(file, { ...s, appendNames: true, forceVardct: false, effort: 7 }));
    }
    for (const filename of names) {
      if (!filename) continue;
      const key = (folder + '/' + filename).toLowerCase();
      const other = first.get(key);
      if (other === undefined) first.set(key, file.id);
      else if (other !== file.id) {
        duplicates.add(other);
        duplicates.add(file.id);
      }
    }
  }
  return duplicates;
}
