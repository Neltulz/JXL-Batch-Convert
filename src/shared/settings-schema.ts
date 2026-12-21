import { z } from 'zod';

export const settingsObjectSchema = z
  .object({
    density: z.enum(['compact', 'comfortable', 'spacious']).default('comfortable'),
    fontScalePercent: z.number().int().min(100).max(130).default(100),
    reduceMotion: z.boolean().default(false),
    zoomPercent: z.number().int().min(50).max(200).default(100),
    logPanelWidth: z.number().int().min(100).max(10000).default(400),
    fileQueueHeight: z.number().int().min(140).max(10000).default(220),
    fileQueueWidth: z.number().int().min(100).max(10000).default(360),
    recoveryHistoryHeight: z.number().int().min(96).max(10000).default(200),
    cjxlPath: z.string().max(32767),
    exrAssumeSrgb: z.boolean().default(true),
    assumeUntaggedSrgb: z.boolean().default(true),
    iffColor: z.enum(['unknown', 'srgb', 'linear-srgb', 'acescg']).default('srgb'),
    outputBitDepth: z
      .union([z.literal('auto'), z.literal(8), z.literal(10), z.literal(12), z.literal(16)])
      .default('auto'),
    preset: z.enum(['default', 'middle', 'screenshot', 'lossless', 'near-lossless', 'custom']),
    distance: z.number().finite().min(0).max(25),
    showQuality: z.boolean().default(false),
    effort: z.number().int().min(1).max(11),
    maxJobs: z.number().int().min(1).max(32),
    encoderThreads: z.union([z.literal('auto'), z.number().int().min(0).max(64)]).default('auto'),
    manualEncoderThreads: z.number().int().min(0).max(64).default(2),
    encoderTimeoutMinutes: z.number().int().min(1).max(1440).default(120),
    minFreeDiskMiB: z.number().int().min(64).max(1048576).default(256),
    minFreeMemoryMiB: z.number().int().min(128).max(1048576).default(512),
    estimatedJobMemoryMiB: z.number().int().min(128).max(1048576).default(512),
    mathMode: z.enum(['vardct', 'modular']),
    forceVardct: z.boolean(),
    progressive: z.boolean(),
    fasterDecoding: z.number().int().min(0).max(4).default(0),
    alphaDistance: z.number().finite().min(0).max(25).default(0),
    keepInvisible: z.boolean().default(true),
    groupOrder: z.enum(['auto', 'scanline', 'center']).default('auto'),
    buffering: z.enum(['auto', 'full', 'streaming']).default('auto'),
    noise: z.boolean(),
    noiseIso: z.number().finite().min(0).max(100000),
    jpegFallback: z.boolean(),
    compareNearLossless: z.boolean().default(false),
    compareJpegTranscode: z.boolean().default(false),
    compareLosslessThresholdPercent: z.number().int().min(0).max(10).default(1),
    appendNames: z.boolean(),
    filenameHdr: z.boolean().default(true),
    filenameMode: z.boolean().default(true),
    filenameBitDepth: z.boolean().default(true),
    filenameColor: z.boolean().default(true),
    filenameProgressive: z.boolean().default(true),
    filenameNoise: z.boolean().default(true),
    stripFilenameBrackets: z.boolean().default(true),

    copyOutputCreationTime: z.boolean().default(true),
    copyOutputModifiedTime: z.boolean().default(true),
    outputPrefix: z
      .string()
      .max(100)
      .regex(/^[^<>:"/\\|?*\x00-\x1f]*$/)
      .default(''),
    outputSuffix: z
      .string()
      .max(100)
      .regex(/^[^<>:"/\\|?*\x00-\x1f]*$/)
      .default(''),
    originalPrefix: z
      .string()
      .max(100)
      .regex(/^[^<>:"/\\|?*\x00-\x1f]*$/)
      .default(''),
    originalSuffix: z
      .string()
      .max(100)
      .regex(/^[^<>:"/\\|?*\x00-\x1f]*$/)
      .default(''),
    originalAction: z.enum(['keep', 'recycle', 'move', 'delete']).default('keep'),
    originalSubfolder: z
      .string()
      .min(1)
      .max(100)
      .refine(
        (name) =>
          !/[<>:"/\\|?*\x00-\x1f]/.test(name) &&
          !/[. ]$/.test(name) &&
          !/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name),
        'Use a valid single folder name'
      )
      .default('_JXLBC_Originals'),
    protectOriginals: z.boolean().default(true),
    protectedOriginalAction: z.enum(['keep', 'move', 'archive']).default('keep'),
    protectedUseConfiguredSubfolder: z.boolean().default(true),
    protectedOriginalDestination: z.enum(['configured', 'custom', 'input']).default('configured'),
    protectedCustomSubfolder: z
      .string()
      .min(1)
      .max(100)
      .refine(
        (name) =>
          !/[<>:"/\\|?*\x00-\x1f]/.test(name) &&
          !/[. ]$/.test(name) &&
          !/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name),
        'Use a valid single folder name'
      )
      .default('_JXLBC_Originals'),
    archivePreset: z
      .enum(['store', 'fastest', 'fast', 'normal', 'maximum', 'ultra'])
      .default('ultra'),
    archiveThreads: z.number().int().min(1).max(16).default(2),
    archiveThumbnail: z.boolean().default(true),
    keepOriginalIfNotSmaller: z.boolean().default(true),
    allowAssumedSrgbOriginalActions: z.boolean().default(false),
    outputMode: z.enum(['original', 'specific', 'subfolder']),
    outputDir: z.string().max(32767),
    folderDefaultsVersion: z.literal(1).default(1),
    subfolder: z
      .string()
      .min(1)
      .max(100)
      .refine(
        (name) =>
          !/[<>:"/\\|?*\x00-\x1f]/.test(name) &&
          !/[. ]$/.test(name) &&
          !/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name),
        'Use a valid single folder name'
      ),
    existingAction: z.enum(['skip', 'overwrite', 'rename-old', 'rename-new']),
    theme: z.enum(['dark', 'light', 'system'])
  })
  .strict();

// Comparison previously applied only to the near-lossless preset. Migrating
// older settings as enabled would silently broaden it to other presets.
export const settingsSchema = z.preprocess((value) => {
  if (value && typeof value === 'object' && !Array.isArray(value) &&
      !Object.prototype.hasOwnProperty.call(value, 'compareLosslessThresholdPercent')) {
    return { ...value, compareNearLossless: false };
  }
  return value;
}, settingsObjectSchema);
