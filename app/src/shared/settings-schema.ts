import { z } from 'zod';

export const settingsSchema = z
  .object({
    logPanelWidth: z.number().int().min(260).max(10000).default(400),
    fileQueueHeight: z.number().int().min(140).max(10000).default(220),
    fileQueueWidth: z.number().int().min(280).max(10000).default(360),
    cjxlPath: z.string().max(32767),
    outputBitDepth: z
      .union([z.literal('auto'), z.literal(8), z.literal(10), z.literal(12), z.literal(16)])
      .default('auto'),
    preset: z.enum(['default', 'middle', 'screenshot', 'lossless', 'near-lossless', 'custom']),
    distance: z.number().finite().min(0).max(25),
    effort: z.number().int().min(1).max(10),
    maxJobs: z.number().int().min(1).max(32),
    mathMode: z.enum(['vardct', 'modular']),
    forceVardct: z.boolean(),
    progressive: z.boolean(),
    noise: z.boolean(),
    noiseIso: z.number().finite().min(0).max(100000),
    jpegFallback: z.boolean(),
    appendNames: z.boolean(),
    outputMode: z.enum(['original', 'specific', 'subfolder']),
    outputDir: z.string().max(32767),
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
