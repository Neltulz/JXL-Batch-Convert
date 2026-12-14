/** Rename retired presets without changing saved quality or other preferences. */
export function migrateSettings(value: unknown): unknown {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value;
  const input = value as Record<string, unknown>;
  const settings =
    input.protectedOriginalDestination === undefined
      ? {
          ...input,
          protectedOriginalDestination:
            input.originalAction === 'recycle' && input.protectedOriginalAction === 'archive'
              ? 'input'
              : 'configured'
        }
      : input;
  if (settings.preset !== 'hdr-lossless' && settings.preset !== 'hdr-balanced') return settings;
  const matchesLossless =
    settings.preset === 'hdr-lossless' &&
    settings.distance === 0 &&
    settings.effort === 7 &&
    settings.mathMode === 'modular' &&
    settings.forceVardct === false &&
    settings.noise === false;
  return { ...settings, preset: matchesLossless ? 'lossless' : 'custom' };
}
