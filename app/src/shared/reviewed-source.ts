import { z } from 'zod';
import type { InputFile, SourceIdentity } from './types';

export const sourceIdentitySchema = z
  .object({
    device: z.string().min(1).max(128),
    inode: z.string().min(1).max(128),
    size: z.number().nonnegative().safe(),
    modified: z.string().min(1).max(128),
    changed: z.string().min(1).max(128),
    sha256: z.string().regex(/^[0-9a-f]{64}$/)
  })
  .strict();
export const reviewedSourceIdentitiesSchema = z
  .record(z.string().uuid(), sourceIdentitySchema.nullable())
  .refine((value) => Object.keys(value).length <= 10000, 'Too many reviewed sources.');

export function applyReviewedSourceIdentities(
  files: InputFile[],
  identities?: Record<string, SourceIdentity | null>
): InputFile[] {
  const parsed =
    identities === undefined ? undefined : reviewedSourceIdentitiesSchema.parse(identities);
  const ids = new Set(files.map((file) => file.id));
  if (parsed && Object.keys(parsed).some((id) => !ids.has(id)))
    throw new Error('A reviewed source refers to a file outside this queue.');
  return files.map((file) => {
    if (parsed?.[file.id] === null) {
      const cleared = { ...file };
      delete cleared.reviewedSourceIdentity;
      return cleared;
    }
    const identity = parsed?.[file.id] ?? file.reviewedSourceIdentity;
    return identity
      ? { ...file, reviewedSourceIdentity: sourceIdentitySchema.parse(identity) }
      : { ...file };
  });
}

export function hasFileOverrides(file: InputFile): boolean {
  return (
    file.colorInterpretation !== undefined ||
    file.exrSelection !== undefined ||
    Object.values(file.encodingOverrides ?? {}).some((value) => value !== undefined)
  );
}
