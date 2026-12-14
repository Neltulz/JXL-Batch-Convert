/** Update known former folder defaults once, without changing custom folder names. */
export function migrateFolderDefaults(value: unknown): unknown {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value;
  const input = value as Record<string, unknown>;
  if (input.folderDefaultsVersion === 1) return input;
  return {
    ...input,
    folderDefaultsVersion: 1,
    ...(['_JXL_Output', '_JXLBC_Out', 'jxl_output'].includes(String(input.subfolder))
      ? { subfolder: '_JXLBC_Output' }
      : {}),
    ...(input.originalSubfolder === '_Originals' ? { originalSubfolder: '_JXLBC_Originals' } : {}),
    ...(input.protectedCustomSubfolder === '_Originals'
      ? { protectedCustomSubfolder: '_JXLBC_Originals' }
      : {})
  };
}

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
