import { open } from 'node:fs/promises';
import type { ColorReviewIssue, InputFile } from '../../shared/types';
import { ColorInterpretationRequired } from '../conversion/color-interpretation-error';
import { inspectExrHeader } from '../conversion/exr';
import { iffTool, inspectIff } from '../conversion/iff';

/** Only missing color information has a review action; unsupported content stays unsupported. */
export async function inspectColorReview(
  file: InputFile,
  decoder: string | undefined,
  signal: AbortSignal
): Promise<ColorReviewIssue | undefined> {
  signal.throwIfAborted();
  if (file.extension.toLowerCase() === '.iff') {
    if (!decoder) return undefined;
    try {
      await inspectIff(file.path, iffTool(decoder), signal);
      return 'iff-unknown-color';
    } catch {
      return undefined;
    }
  }
  if (file.extension.toLowerCase() !== '.exr') return undefined;
  const handle = await open(file.path, 'r');
  try {
    const header = Buffer.alloc(Math.min((await handle.stat()).size, 1024 * 1024));
    await handle.read(header, 0, header.length, 0);
    signal.throwIfAborted();
    try {
      inspectExrHeader(header);
    } catch (error) {
      if (error instanceof ColorInterpretationRequired) return error.reviewIssue;
    }
    return undefined;
  } finally {
    await handle.close();
  }
}
