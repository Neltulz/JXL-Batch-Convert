import type { FileDetails, InputFile, Settings } from '../../../shared/types';
import { comparisonFilename, plannedFilename, plannedStem } from './preflight-output';
import { isConvertibleFormat, stillExtensions } from './file-warnings';

// Mirror mixed_service admission separately from mixed_batch per-job checks.
// A failed admission stops every file, even when only one input conflicts.
export function admissionIssue(file: InputFile, s: Settings): string | undefined {
  const ext = file.extension.toLowerCase();
  if (s.noise && ext !== '.png') {
    if (!isJpeg(ext)) return 'Turn off photon noise or use only PNG and JPEG files.';
    if (!s.forceVardct && s.outputBitDepth === 'auto')
      return 'Turn off photon noise or enable JPEG pixel re-encoding.';
  }
  const cleaned = plannedStem(file, s);
  if (cleaned === '' && isConvertibleFormat(ext))
    return 'Removing bracketed text leaves an empty filename. Turn off bracket removal or rename the input.';
  if (ext === '.jxl' && s.outputMode === 'original' && s.existingAction !== 'rename-new' &&
      [plannedFilename(file, s), comparisonFilename(file, s)].some(name => name?.toLowerCase() === file.name.toLowerCase()))
    return 'JXL output cannot replace its source. Choose Rename new or another output folder.';
  if (isJxr(ext) && (s.outputMode !== 'original' || s.existingAction === 'rename-new' ||
      s.appendNames || s.outputPrefix || s.outputSuffix))
    return 'For JPEG XR use the input folder, turn off added names, clear prefix and suffix, and change Rename new to Skip existing.';
  if (ext === '.exr' && file.exrSelection)
    return 'Batch conversion cannot extract a selected EXR layer. Remove this file or export the layer separately.';
  if (['.iff', '.exr'].includes(ext) && !file.reviewedSourceIdentity &&
      (file.colorInterpretation || file.iffAlpha || file.encodingOverrides))
    return 'Review the source again to verify the saved choices against this file.';
}

const isJpeg = (ext: string) => /^\.(jpe?g|jpe|jfif)$/.test(ext);
const isJxr = (ext: string) => ['.jxr', '.wdp', '.hdp'].includes(ext);

export function formatIssue(file: InputFile, s: Settings, details?: FileDetails): string | undefined {
  const ext = file.extension.toLowerCase();
  if (!isConvertibleFormat(ext)) return `Cannot convert ${ext} files yet. Remove this file or convert it separately.`;
  const jpeg = isJpeg(ext);
  if (jpeg && file.encodingOverrides) s = {
    ...s,
    distance: file.encodingOverrides.distance ?? s.distance,
    effort: file.encodingOverrides.effort ?? s.effort,
    outputBitDepth: file.encodingOverrides.outputBitDepth ?? s.outputBitDepth
  };
  const pixels = s.forceVardct || s.outputBitDepth !== 'auto';
  const tiff = ext === '.tif' || ext === '.tiff';
  const transparency = s.alphaDistance !== 0 || !s.keepInvisible;
  const advanced = transparency || s.progressive || s.fasterDecoding !== 0 || s.buffering !== 'auto';
  if (ext === '.png' || ext === '.jxl') return;
  const single = s.encoderThreads === 'auto' || s.encoderThreads === 1;
  if (jpeg && !pixels) {
    if (!single || s.effort !== 7) return 'For JPEG reconstruction use effort 7 and Auto or one encoder thread.';
    return;
  }
  if (jpeg && s.distance > 0) {
    if (!single || !s.assumeUntaggedSrgb || s.mathMode !== 'vardct' || s.distance < 0.1 || s.distance > 5 || s.effort > 9)
      return 'For lossy JPEG use VarDCT, distance 0.1–5, effort 1–9, assumed sRGB and Auto or one thread.';
    return;
  }
  if (advanced && (!tiff || transparency))
    return 'Reset advanced encoding options for this format (progressive, decoding, transparency or buffering).';
  if (jpeg) {
    if (s.preset === 'lossless' && s.mathMode !== 'modular')
      return 'Lossless JPEG pixel conversion requires Modular mode.';
    if (s.preset === 'lossless' && s.distance === 0 && s.forceVardct &&
        s.outputBitDepth === 'auto' && s.assumeUntaggedSrgb && single && s.effort >= 1 && s.effort <= 9)
      return;
    if (!single || !s.assumeUntaggedSrgb || s.effort !== 3 || s.outputBitDepth !== 'auto' || !s.forceVardct)
      return 'For JPEG pixel conversion at distance 0 use assumed sRGB, effort 3, Auto depth, forced VarDCT and Auto or one thread.';
    return;
  }
  const { distance, effort, outputBitDepth: depth } =
    ext === '.exr' || ext === '.iff' ? { ...s, ...file.encodingOverrides } : s;
  const modular = !s.forceVardct && s.mathMode === 'modular';
  const vardct = s.forceVardct && s.mathMode === 'vardct';
  if (['.iff', '.exr', '.avif'].includes(ext)) {
    const comparing = s.compareNearLossless && distance > 0;
    if (comparing && ext === '.iff' && file.iffAlpha)
      return 'RGBA16 IFF requires lossless conversion. Turn off comparison and choose Modular, distance 0 and effort 4.';
    if (comparing && (!single || depth !== 'auto' || !vardct || distance < 0.1 || distance > 5 || effort > 9))
      return 'Comparison requires Auto depth, Auto or one thread, forced VarDCT, distance 0.1–5 and effort 1–9.';
    const lossless = !comparing && modular && distance === 0 && effort === 4;
    const lossy = (ext !== '.iff' || comparing) && vardct && distance >= 0.1 && distance <= 5 && effort <= 9;
    if (!single || depth !== 'auto' || !(lossless || lossy))
      return 'Use Auto depth and Auto or one thread. Choose Modular with forced VarDCT off, distance 0 and effort 4.' +
        (ext === '.iff' ? '' : ' Or force VarDCT with distance 0.1–5 and effort 1–9.');
  } else if (isJxr(ext)) {
    if (!single || depth !== 'auto' || distance > 5 || effort > 9 || s.groupOrder !== 'auto' || !(modular || (vardct && distance > 0)))
      return 'Use Auto depth, group order and threads, effort 1–9 and distance up to 5. Use Modular without forced VarDCT or force VarDCT with positive distance.';
  } else {
    const still = stillExtensions.has(ext);
    if (!tiff && !s.assumeUntaggedSrgb) return 'Enable the untagged sRGB assumption only if it matches the source.';
    if (!single || distance > 5 || effort > 9) return 'Choose Auto or one thread, distance 0–5 and effort 1–9.';
    if (depth !== 'auto' && depth !== 8 && !(depth === 16 && (still || tiff))) return 'Choose Auto output bit depth for this format.';
    const meta = details?.metadata;
    if (still && meta?.width && meta.height && meta.width * meta.height > 64 * 1024 * 1024)
      return 'This image exceeds the verification size limit. Convert a smaller copy.';
    if (still && meta?.bitDepth && depth !== 'auto' && depth !== (meta.bitDepth <= 8 ? 8 : 16))
      return 'Choose Auto output bit depth to match this source.';
    if (still && meta?.hasIcc) return 'Embedded profiles are unsupported here. Use a color-managed export in another format.';
  }
}

export function sourceIssue(file: InputFile, s: Settings, details?: FileDetails): string | undefined {
  const ext = file.extension.toLowerCase();
  const color = file.colorInterpretation;
  if (ext === '.iff') {
    if (file.iffAlpha) {
      if (file.iffAlpha !== 'straight' || !color || !['srgb', 'linear-srgb', 'acescg'].includes(color))
        return 'Review IFF color and alpha. Only supported straight-alpha RGBA16 files can use an alpha choice.';
    } else if ((color ?? s.iffColor) !== 'srgb')
      return 'Review the IFF source color. Standard RGB conversion requires sRGB.';
  }
  if (ext === '.exr') {
    if (details?.reviewIssue === 'exr-channels') return 'Review the EXR channels. Export a supported RGB image if layer extraction is needed.';
    if (color === 'require-metadata' || (!s.exrAssumeSrgb && color !== 'linear-srgb'))
      return 'Review the EXR source color. Batch conversion requires a supported linear sRGB interpretation.';
  }
}
