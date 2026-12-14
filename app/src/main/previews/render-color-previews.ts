import { open, rm, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import type { ColorChoicePreview, InputFile, Settings } from '../../shared/types';
import { encoderArguments } from '../conversion/arguments';
import {
  exrFloatEncodingArguments,
  inspectExrHeader,
  prepareExr,
  verifyExrAlphaOutput
} from '../conversion/exr';
import { iffTool, inspectIff, prepareIff, verifyIffColor } from '../conversion/iff';
import { iffColorEncoding, type IffColor } from '../conversion/iff-color';
import { verifyExrColorOutput, type ExrLinearColor } from '../conversion/exr-color';
import { runTool } from '../conversion/encoder';
import { SourceSnapshot } from '../conversion/source-identity';
import { ColorInterpretationRequired } from '../conversion/color-interpretation-error';
import { createTemporaryDirectory } from '../conversion/temporary-directory';
import { inspectionFailure } from './failure-message';
import { previewTools } from './color-metadata';
import { renderThumbnail } from './render-thumbnail';
import { scaleColorPreview, type ScaledPreviewSource } from './scale-color-preview';

class ColorPreviewError extends Error {}
const maxPixels = 16 * 1024 * 1024;
function checkDimensions(info: { width: number; height: number }, limit = maxPixels): void {
  if (!Number.isSafeInteger(info.width * info.height) || info.width * info.height > limit)
    throw new ColorPreviewError(
      `Color preview is limited to ${limit / 1024 ** 2} megapixels. The original is unchanged.`
    );
}
/** Encode the selected settings into disposable JXL candidates, then color-manage for display. */
export async function renderColorPreviews(
  file: InputFile,
  settings: Settings,
  imageDecoder: string,
  signal: AbortSignal
): Promise<ColorChoicePreview[]> {
  const extension = file.extension.toLowerCase();
  if (extension !== '.exr' && extension !== '.iff')
    throw new Error('Color previews support EXR and IFF files only.');
  let choices: ColorChoicePreview['interpretation'][] =
    extension === '.iff'
      ? ['srgb', 'linear-srgb', 'acescg']
      : ['linear-srgb', 'acescg', 'linear-rec2020', 'linear-p3'];
  let source: SourceSnapshot | undefined;
  let scaledSource: ScaledPreviewSource | undefined;
  try {
    if ((await stat(file.path)).size > 1024 ** 3)
      throw new ColorPreviewError('Color preview is limited to source files up to 1 GiB.');
    source = await SourceSnapshot.capture(file.path, signal);
    if (source.identity.size > 1024 ** 3)
      throw new ColorPreviewError('Color preview is limited to source files up to 1 GiB.');
    if (extension === '.exr') {
      if (settings.outputBitDepth !== 'auto')
        throw new ColorPreviewError(
          'EXR requires Output bit depth Auto to preserve floating-point samples.'
        );
      const handle = await open(file.path, 'r');
      try {
        const header = Buffer.alloc(Math.min(source.identity.size, 1024 * 1024));
        await handle.read(header, 0, header.length, 0);
        const info = inspectExrHeader(header, true, file.exrSelection);
        checkDimensions(info, 256 * 1024 * 1024);
        if (info.width * info.height > maxPixels) scaledSource = info;
        // The strict parser still rejects incompatible tagged primaries and unsupported features.
        let tagged = false;
        try {
          inspectExrHeader(header, false, file.exrSelection);
          tagged = true;
        } catch {
          /* Missing metadata is the only assumption accepted above. */
        }
        if (tagged) choices = ['require-metadata'];
      } finally {
        await handle.close();
      }
    } else {
      const info = await inspectIff(file.path, iffTool(imageDecoder), signal);
      checkDimensions(info, 256 * 1024 * 1024);
      if (info.width * info.height > maxPixels) scaledSource = info;
    }
    const results: ColorChoicePreview[] = [];
    for (const interpretation of choices) {
      if (signal.aborted) return [];
      results.push(
        await renderCandidate(file, settings, imageDecoder, interpretation, signal, scaledSource)
      );
    }
    await source.assertUnchanged(signal);
    return results.map((result) => ({
      ...result,
      ...(extension === '.exr' && file.exrSelection ? { exrSelection: file.exrSelection } : {}),
      ...(result.preview ? { sourceIdentity: source!.identity } : {})
    }));
  } catch (error) {
    if (signal.aborted) return [];
    const previewError =
      error instanceof ColorPreviewError || error instanceof ColorInterpretationRequired
        ? error.message
        : error instanceof Error &&
            /Source (?:changed|was replaced)|File changed while/i.test(error.message)
          ? 'The source changed while its color preview was generated. Add the file again.'
          : inspectionFailure(error, 'Preview');
    return choices.map((interpretation) => ({ interpretation, preview: null, previewError }));
  } finally {
    await source?.close();
  }
}

async function renderCandidate(
  file: InputFile,
  settings: Settings,
  decoder: string,
  interpretation: ColorChoicePreview['interpretation'],
  signal: AbortSignal,
  scaledSource?: ScaledPreviewSource
): Promise<ColorChoicePreview> {
  const directory = await createTemporaryDirectory('color-preview');
  let prepared:
    Awaited<ReturnType<typeof prepareExr>> | Awaited<ReturnType<typeof prepareIff>> | undefined;
  try {
    const exr = file.extension.toLowerCase() === '.exr';
    const iffColor: IffColor =
      interpretation === 'srgb' || interpretation === 'acescg' ? interpretation : 'linear-srgb';
    const scaled = scaledSource
      ? await scaleColorPreview(file, decoder, interpretation, directory, scaledSource, signal)
      : undefined;
    prepared = exr
      ? await prepareExr(
          scaled ?? file.path,
          decoder,
          1,
          signal,
          interpretation === 'require-metadata' ? false : (interpretation as ExrLinearColor),
          scaled ? undefined : file.exrSelection
        )
      : scaled
        ? undefined
        : await prepareIff(file.path, iffTool(decoder), 1, signal, iffColor);
    const input = prepared?.path ?? scaled;
    if (!input) throw new Error('Missing preview intermediate.');
    const encoded = join(directory, 'candidate.jxl');
    const display = join(directory, 'display.png');
    const args = encoderArguments(
      input,
      encoded,
      exr ? settings : { ...settings, keepInvisible: true, alphaDistance: 0 },
      1
    );
    args.push(
      ...(prepared && 'args' in prepared
        ? prepared.args
        : ['-x', `color_space=${iffColorEncoding(iffColor)}`])
    );
    if (exr) args.push(...exrFloatEncodingArguments(settings));
    await runTool(settings.cjxlPath, args, signal);
    if (exr && prepared && 'info' in prepared && 'alpha' in prepared.info && prepared.info.alpha)
      await verifyExrAlphaOutput(
        scaled ?? file.path,
        encoded,
        decoder,
        signal,
        scaled ? undefined : file.exrSelection,
        settings.distance === 0 && settings.keepInvisible,
        settings.alphaDistance === 0
      );
    if (exr && prepared && 'colorSpace' in prepared.info)
      await verifyExrColorOutput(
        encoded,
        prepared.info.colorSpace,
        previewTools(decoder).inspector,
        signal
      );
    if (!exr && interpretation !== 'require-metadata')
      await verifyIffColor(encoded, previewTools(decoder).inspector, iffColor, signal);
    if ((await stat(encoded)).size > 256 * 1024 ** 2)
      throw new ColorPreviewError(
        'Color preview candidate exceeds the 256 MiB temporary output limit.'
      );
    await runTool(
      previewTools(decoder).decoder,
      [
        encoded,
        display,
        '--display_nits=203',
        '--color_space=RGB_D65_SRG_Rel_SRG',
        '--bits_per_sample=8',
        '--num_threads=1'
      ],
      signal
    );
    const preview = await renderThumbnail(
      { ...file, path: display, extension: '.png' },
      decoder,
      signal,
      exr ? undefined : { maxDimension: 1024, maxBytes: 8 * 1024 * 1024 }
    );
    return {
      interpretation,
      preview,
      ...(scaledSource
        ? {
            previewNote: `Scaled color preview from ${scaledSource.width}×${scaledSource.height} to fit 1024×1024 before JXL encoding. Full-resolution detail and output size may differ.`
          }
        : {})
    };
  } catch (error) {
    return {
      interpretation,
      preview: null,
      previewError:
        error instanceof ColorPreviewError || error instanceof ColorInterpretationRequired
          ? error.message
          : inspectionFailure(error, 'Preview')
    };
  } finally {
    try {
      await prepared?.cleanup();
    } finally {
      if (
        dirname(resolve(directory)) !== resolve(tmpdir()) ||
        !basename(directory).startsWith('jxl-color-preview-')
      )
        throw new Error('Invalid color preview temporary directory.');
      await rm(directory, { recursive: true, force: true });
    }
  }
}
