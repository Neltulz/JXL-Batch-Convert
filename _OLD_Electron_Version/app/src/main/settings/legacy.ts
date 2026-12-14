import { settingsSchema } from '../../shared/settings-schema';
import { defaultSettings } from '../../shared/settings';
import type { Settings } from '../../shared/types';
import { migrateSettings } from './migrate';

export function importLegacySettings(value: unknown, encoder: string): Settings {
  const current = settingsSchema.safeParse(migrateSettings(value));
  if (current.success) return current.data;
  if (!value || typeof value !== 'object') throw new Error('Invalid settings file');
  // A malformed modern file must not fall through to the unrelated NW.js format.
  if ('preset' in value) throw new Error('Invalid settings file');
  const old = value as Record<string, unknown>;
  const defaults = defaultSettings(encoder);
  return settingsSchema.parse({
    ...defaults,
    // Legacy configurations did not choose an original-file action.
    originalAction: 'keep',
    protectedOriginalAction: 'move',
    cjxlPath: old.cjxlPath ?? encoder,
    distance: Number(old.jxl_distance ?? defaults.distance),
    effort: Number(old.jxl_effort ?? defaults.effort),
    maxJobs: Number(old.jxl_max_parallel_jobs ?? defaults.maxJobs),
    mathMode: String(old.selectedPreset ?? '').includes('Modular') ? 'modular' : 'vardct',
    forceVardct: old.jxl_force_vardct ?? defaults.forceVardct,
    progressive: old.jxl_enable_progressive ?? false,
    noise: old.jxl_add_noise ?? false,
    noiseIso: Number(old.jxl_noise_iso ?? 10),
    jpegFallback: old.jxl_jpeg_fallback ?? true,
    appendNames: old.appendNamesWithInfo ?? true,
    outputMode: String(old.outputMode ?? 'subfolder').toLowerCase(),
    outputDir: old.specificPath ?? '',
    subfolder: old.subfolderName ?? defaults.subfolder,
    existingAction: String(old.fileExistsAction ?? 'overwrite')
      .toLowerCase()
      .replaceAll(' ', '-'),
    theme: String(old.theme ?? 'dark').toLowerCase(),
    preset: 'custom'
  });
}
