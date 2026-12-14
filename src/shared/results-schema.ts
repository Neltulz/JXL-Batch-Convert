import { z } from 'zod';
import type { ConversionResult } from './types';

/** Conversion outcomes and original actions remain independent in exported rows. */
export const conversionResultsSchema = z
  .array(
    z
      .object({
        name: z.string().max(32767),
        status: z.string().max(64),
        message: z.string().max(131072).optional(),
        outputPath: z.string().max(32767).optional(),
        inputBytes: z.number().nonnegative().optional(),
        outputBytes: z.number().nonnegative().optional(),
        reviewIssue: z
          .enum([
            'exr-missing-color',
            'exr-channels',
            'iff-unknown-color',
            'floating-point-bit-depth',
            'exr-lossless-effort',
            'source-changed',
            'output-uncertain'
          ])
          .optional(),
        original: z
          .object({
            id: z.string().uuid(),
            fileId: z.string().uuid(),
            sourcePath: z.string().min(1).max(32767),
            outputPath: z.string().min(1).max(32767),
            destinationPath: z.string().max(32767).optional(),
            stagingPath: z.string().max(32767).optional(),
            status: z.enum([
              'pending',
              'kept',
              'moved',
              'archived',
              'recycled',
              'deleted',
              'blocked',
              'failed'
            ]),
            reasons: z.array(z.string().max(32767)).max(1000),
            message: z.string().max(131072)
          })
          .strict()
          .optional()
      })
      .strict()
  )
  .max(10000) satisfies z.ZodType<ConversionResult[]>;
