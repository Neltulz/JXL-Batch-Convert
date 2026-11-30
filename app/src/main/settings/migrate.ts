/** Rename retired presets without changing saved quality or other preferences. */
export function migrateSettings(value: unknown): unknown {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value;
  const settings = value as Record<string, unknown>;
  if (settings.preset !== 'hdr-lossless' && settings.preset !== 'hdr-balanced') return value;
  const matchesLossless =
    settings.preset === 'hdr-lossless' &&
    settings.distance === 0 &&
    settings.effort === 7 &&
    settings.mathMode === 'modular' &&
    settings.forceVardct === false &&
    settings.noise === false;
  return { ...settings, preset: matchesLossless ? 'lossless' : 'custom' };
}
