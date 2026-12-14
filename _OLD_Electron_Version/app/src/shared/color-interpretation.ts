import { z } from 'zod';
import type { ColorInterpretation, ExrColorAssumption, InputFile, Settings } from './types';

export const colorInterpretationSchema = z.enum([
  'require-metadata',
  'srgb',
  'linear-srgb',
  'acescg',
  'linear-rec2020',
  'linear-p3'
]);
export const colorInterpretationsSchema = z
  .record(z.string().uuid(), colorInterpretationSchema.nullable())
  .refine((value) => Object.keys(value).length <= 10000, 'Too many color choices.');

/** Validate against the actual source path, never a renderer-supplied extension. */
export function validateColorInterpretation(path: string, choice: ColorInterpretation): void {
  colorInterpretationSchema.parse(choice);
  if (/\.exr$/i.test(path) && choice !== 'srgb') return;
  if (
    /\.iff$/i.test(path) &&
    ['require-metadata', 'srgb', 'linear-srgb', 'acescg'].includes(choice)
  )
    return;
  throw new Error('This source format does not support the selected color interpretation.');
}

export function applyColorInterpretations(
  files: InputFile[],
  choices?: Record<string, ColorInterpretation | null>
): InputFile[] {
  if (choices) {
    colorInterpretationsSchema.parse(choices);
    const ids = new Set(files.map((file) => file.id));
    if (Object.keys(choices).some((id) => !ids.has(id)))
      throw new Error('A color choice refers to a file outside this queue.');
  }
  return files.map((file) => {
    if (choices?.[file.id] === null) {
      const cleared = { ...file };
      delete cleared.colorInterpretation;
      return cleared;
    }
    const choice = choices?.[file.id] ?? file.colorInterpretation;
    if (choice === undefined) return { ...file };
    validateColorInterpretation(file.path, choice);
    return { ...file, colorInterpretation: choice };
  });
}

/** Resolve a per-file choice without mutating shared batch settings. */
export function effectiveColorSettings(file: InputFile, settings: Settings): Settings {
  const choice = file.colorInterpretation;
  if (choice === undefined) return settings;
  validateColorInterpretation(file.path, choice);
  return /\.exr$/i.test(file.path)
    ? { ...settings, exrAssumeSrgb: choice === 'linear-srgb' }
    : {
        ...settings,
        iffColor: ['srgb', 'linear-srgb', 'acescg'].includes(choice)
          ? (choice as Settings['iffColor'])
          : 'unknown'
      };
}

/** Preserve the existing global sRGB switch while allowing explicit per-file linear assumptions. */
export function effectiveExrColorAssumption(
  file: InputFile,
  settings: Settings
): ExrColorAssumption | false {
  if (!/\.exr$/i.test(file.path)) throw new Error('EXR source assumptions require an EXR source.');
  const choice = file.colorInterpretation;
  if (choice === undefined) return settings.exrAssumeSrgb ? 'linear-srgb' : false;
  validateColorInterpretation(file.path, choice);
  if (choice === 'require-metadata') return false;
  if (choice === 'srgb') throw new Error('EXR source assumptions must be linear.');
  return choice;
}
