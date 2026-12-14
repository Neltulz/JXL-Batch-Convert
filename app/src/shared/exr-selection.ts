import { z } from 'zod';
import type { InputFile } from './types';

export const exrChannelSelectionSchema = z
  .object({
    layer: z
      .string()
      .max(250)
      .regex(/^[\x20-\x7e]*$/)
      .refine((v) => !/[,{}=]/.test(v), 'Unsupported EXR layer name.')
  })
  .strict();
export const exrSelectionsSchema = z
  .record(z.string().uuid(), exrChannelSelectionSchema.nullable())
  .refine((value) => Object.keys(value).length <= 10000, 'Too many EXR selections.');

export function applyExrSelections(
  files: InputFile[],
  selections?: Record<string, InputFile['exrSelection'] | null>
): InputFile[] {
  const parsed = selections === undefined ? undefined : exrSelectionsSchema.parse(selections);
  const ids = new Set(files.map((file) => file.id));
  if (parsed && Object.keys(parsed).some((id) => !ids.has(id)))
    throw new Error('An EXR selection refers to a file outside this queue.');
  return files.map((file) => {
    if (parsed?.[file.id] === null) {
      const result = { ...file };
      delete result.exrSelection;
      return result;
    }
    const selection = parsed?.[file.id] ?? file.exrSelection;
    if (selection === undefined) return { ...file };
    if (!/\.exr$/i.test(file.path)) throw new Error('Channel selection requires an EXR source.');
    return { ...file, exrSelection: exrChannelSelectionSchema.parse(selection) };
  });
}
