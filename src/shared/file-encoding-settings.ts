import { z } from 'zod';
import { settingsObjectSchema } from './settings-schema';
import { effectiveColorSettings } from './color-interpretation';
import type { FileEncodingSettings, InputFile, Settings } from './types';

export const fileEncodingSettingsSchema = z
  .object({
    distance: settingsObjectSchema.shape.distance.optional(),
    effort: settingsObjectSchema.shape.effort.optional(),
    outputBitDepth: settingsObjectSchema.shape.outputBitDepth.removeDefault().optional()
  })
  .strict();
export const encodingOverridesSchema = z
  .record(z.string().uuid(), fileEncodingSettingsSchema.nullable())
  .refine((value) => Object.keys(value).length <= 10000, 'Too many file settings.');

export function applyFileEncodingOverrides(
  files: InputFile[],
  overrides?: Record<string, FileEncodingSettings | null>
): InputFile[] {
  const parsed = overrides === undefined ? undefined : encodingOverridesSchema.parse(overrides);
  const ids = new Set(files.map((file) => file.id));
  if (parsed && Object.keys(parsed).some((id) => !ids.has(id)))
    throw new Error('Encoding settings refer to a file outside this queue.');
  return files.map((file) => {
    if (parsed?.[file.id] === null) {
      const cleared = { ...file };
      delete cleared.encodingOverrides;
      return cleared;
    }
    // A provided empty object deliberately clears all saved overrides for this file.
    const choice = parsed?.[file.id] ?? file.encodingOverrides;
    if (choice === undefined) return { ...file };
    return { ...file, encodingOverrides: fileEncodingSettingsSchema.parse(choice) };
  });
}

export function effectiveFileSettings(file: InputFile, settings: Settings): Settings {
  const overrides =
    file.encodingOverrides === undefined
      ? undefined
      : fileEncodingSettingsSchema.parse(file.encodingOverrides);
  // Only explicitly present values override globals. An optional undefined key
  // must never erase a valid global setting at a direct terminal/API boundary.
  const merged = overrides
    ? {
        ...settings,
        ...(overrides.distance !== undefined ? { distance: overrides.distance } : {}),
        ...(overrides.effort !== undefined ? { effort: overrides.effort } : {}),
        ...(overrides.outputBitDepth !== undefined
          ? { outputBitDepth: overrides.outputBitDepth }
          : {})
      }
    : settings;
  return effectiveColorSettings(file, merged);
}
