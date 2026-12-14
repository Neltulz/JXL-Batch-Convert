import { ColorInterpretationRequired } from './color-interpretation-error';
import { runTool } from './encoder';
import type { ExrColorAssumption } from '../../shared/types';

export type ExrLinearColor = ExrColorAssumption;
interface ExrAttribute {
  type: string;
  value: Buffer;
}
export const exrLinearColors = {
  'linear-srgb': {
    label: 'linear sRGB / Rec.709',
    chromaticities: [0.64, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329],
    encoding: 'RGB_D65_SRG_Rel_Lin',
    primaries: 'sRGB'
  },
  acescg: {
    label: 'ACEScg',
    chromaticities: [0.713, 0.293, 0.165, 0.83, 0.128, 0.044, 0.32168, 0.33767],
    encoding: 'RGB_0.32168;0.33767_0.713;0.293;0.165;0.830;0.128;0.044_Rel_Lin',
    primaries: 'Custom'
  },
  'linear-rec2020': {
    label: 'linear Rec.2020',
    chromaticities: [0.708, 0.292, 0.17, 0.797, 0.131, 0.046, 0.3127, 0.329],
    encoding: 'RGB_D65_202_Rel_Lin',
    primaries: 'Rec.2100'
  },
  'linear-p3': {
    label: 'linear P3-D65',
    chromaticities: [0.68, 0.32, 0.265, 0.69, 0.15, 0.06, 0.3127, 0.329],
    encoding: 'RGB_D65_DCI_Rel_Lin',
    primaries: 'P3'
  }
} as const;

/** Classify supported linear RGB metadata; an assumption never overrides an existing attribute. */
export function resolveExrColor(
  chromaticities: ExrAttribute | undefined,
  adoptedNeutral?: ExrAttribute,
  assumption: boolean | ExrLinearColor = false
): { colorSpace: ExrLinearColor; assumedColor?: true } {
  let colorSpace: ExrLinearColor = 'linear-srgb';
  if (!chromaticities) {
    if (!assumption)
      throw new ColorInterpretationRequired(
        'exr-missing-color',
        'EXR is missing chromaticities; review its color interpretation before conversion.'
      );
    if (typeof assumption === 'string') {
      if (!Object.hasOwn(exrLinearColors, assumption))
        throw new Error('Unsupported EXR source color assumption.');
      colorSpace = assumption;
    }
  } else {
    if (chromaticities.type !== 'chromaticities' || chromaticities.value.length !== 32)
      throw new Error('Invalid EXR chromaticities metadata.');
    const values = Array.from({ length: 8 }, (_, i) => chromaticities.value.readFloatLE(i * 4));
    const match = (Object.keys(exrLinearColors) as ExrLinearColor[]).find((name) =>
      values.every(
        (value, i) =>
          Number.isFinite(value) &&
          Math.abs(value - exrLinearColors[name].chromaticities[i]) <= 0.0001
      )
    );
    if (!match)
      throw new Error('EXR chromaticities do not match a supported linear RGB color space.');
    colorSpace = match;
  }
  if (adoptedNeutral) {
    const expected = exrLinearColors[colorSpace].chromaticities.slice(6);
    if (
      adoptedNeutral.type !== 'v2f' ||
      adoptedNeutral.value.length !== 8 ||
      expected.some(
        (value, i) =>
          !Number.isFinite(adoptedNeutral.value.readFloatLE(i * 4)) ||
          Math.abs(value - adoptedNeutral.value.readFloatLE(i * 4)) > 0.0001
      )
    )
      throw new Error('EXR adopted neutral does not match its supported RGB white point.');
  }
  return { colorSpace, ...(!chromaticities ? { assumedColor: true as const } : {}) };
}

export function exrColorEncoding(color: ExrLinearColor): string {
  return exrLinearColors[color].encoding;
}

/** Same check for RGB and RGBA; channel/alpha geometry is verified by the separate sample verifier. */
export function assertExrColorOutput(text: string, color: ExrLinearColor): void {
  if (
    !/32-bit float \(8 exponent bits\)/i.test(text) ||
    !/^Color space:\s*RGB\s*$/im.test(text) ||
    !/^Transfer function:\s*Linear\s*$/im.test(text)
  )
    throw new Error('EXR JXL floating-point precision or linear RGB encoding was lost.');
  if (color === 'acescg') {
    const white = text.match(/^White point:\s*Custom\s*\(x=([-\d.]+),y=([-\d.]+)\)\s*$/im);
    const primaries = text.match(
      /^Primaries:\s*Custom\s*-\s*red\(x=([-\d.]+),y=([-\d.]+)\),\s*green\(x=([-\d.]+),y=([-\d.]+)\),\s*blue\(x=([-\d.]+),y=([-\d.]+)\)\s*$/im
    );
    const values = primaries && white ? [...primaries.slice(1), ...white.slice(1)].map(Number) : [];
    if (
      values.length !== 8 ||
      values.some(
        (value, i) =>
          !Number.isFinite(value) ||
          Math.abs(value - exrLinearColors.acescg.chromaticities[i]) > 0.000011
      )
    )
      throw new Error('EXR JXL ACEScg AP1 primaries or D60 white point were lost.');
  } else if (
    !/^White point:\s*D65\s*$/im.test(text) ||
    text.match(/^Primaries:\s*(.+?)\s*$/im)?.[1] !== exrLinearColors[color].primaries
  )
    throw new Error('EXR JXL source primaries or white point were lost.');
}

export async function verifyExrColorOutput(
  file: string,
  color: ExrLinearColor,
  inspector: string,
  signal: AbortSignal
): Promise<void> {
  const result = await runTool(inspector, ['-v', file], signal);
  assertExrColorOutput(result.stdout + result.stderr, color);
}
