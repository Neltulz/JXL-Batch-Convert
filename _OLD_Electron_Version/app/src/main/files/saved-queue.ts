import { z } from 'zod';
import { isAbsolute } from 'node:path';
import { settingsSchema } from '../../shared/settings-schema';
import { migrateSettings } from '../settings/migrate';
import { fileEncodingSettingsSchema } from '../../shared/file-encoding-settings';
import { sourceIdentitySchema } from '../../shared/reviewed-source';
import { exrChannelSelectionSchema } from '../../shared/exr-selection';
import {
  colorInterpretationSchema,
  validateColorInterpretation
} from '../../shared/color-interpretation';
import { identifyFile, sameIdentity } from '../conversion/source-identity';
import type { InputFile, Settings } from '../../shared/types';

const entry = z
  .object({
    path: z.string().min(1).max(32767).refine(isAbsolute),
    colorInterpretation: colorInterpretationSchema.optional(),
    encodingOverrides: fileEncodingSettingsSchema.optional(),
    exrSelection: exrChannelSelectionSchema.optional(),
    reviewedSourceIdentity: sourceIdentitySchema.optional(),
    relativeDirectory: z
      .string()
      .max(32767)
      .refine((value) => !isAbsolute(value) && !value.split(/[\\/]/).includes('..'))
  })
  .strict();
const identity = z
  .object({
    device: z.string(),
    inode: z.string(),
    size: z.number().nonnegative(),
    modified: z.string(),
    changed: z.string(),
    sha256: z.string().regex(/^[0-9a-f]{64}$/)
  })
  .strict();
export const savedQueueSchema = z.discriminatedUnion('version', [
  z
    .object({
      version: z.literal(2),
      files: z.array(entry).max(10000),
      settings: z.preprocess(migrateSettings, settingsSchema)
    })
    .strict(),
  z
    .object({
      version: z.literal(3),
      files: z.array(entry.extend({ identity })).max(10000),
      settings: z.preprocess(migrateSettings, settingsSchema)
    })
    .strict()
]);
export async function createSavedQueue(files: InputFile[], settings: Settings) {
  const entries = [];
  for (const file of files) {
    if (file.colorInterpretation !== undefined)
      validateColorInterpretation(file.path, file.colorInterpretation);
    entries.push({
      path: file.path,
      relativeDirectory: file.relativeDirectory ?? '',
      ...(file.colorInterpretation ? { colorInterpretation: file.colorInterpretation } : {}),
      ...(file.exrSelection
        ? { exrSelection: exrChannelSelectionSchema.parse(file.exrSelection) }
        : {}),
      ...(file.reviewedSourceIdentity
        ? { reviewedSourceIdentity: sourceIdentitySchema.parse(file.reviewedSourceIdentity) }
        : {}),
      ...(file.encodingOverrides
        ? { encodingOverrides: fileEncodingSettingsSchema.parse(file.encodingOverrides) }
        : {}),
      identity: await identifyFile(file.path, AbortSignal.timeout(120000))
    });
  }
  return { version: 3 as const, files: entries, settings };
}
export async function savedFileMatches(
  path: string,
  expected: z.infer<typeof identity>
): Promise<boolean> {
  try {
    return sameIdentity(expected, await identifyFile(path, AbortSignal.timeout(120000)));
  } catch {
    return false;
  }
}
