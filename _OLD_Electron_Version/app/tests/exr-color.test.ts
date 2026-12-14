import { describe, expect, it } from 'vitest';
import {
  assertExrColorOutput,
  exrColorEncoding,
  exrLinearColors,
  resolveExrColor,
  type ExrLinearColor
} from '../src/main/conversion/exr-color';

const attribute = (values: readonly number[], type = 'chromaticities') => {
  const value = Buffer.alloc(values.length * 4);
  values.forEach((sample, i) => value.writeFloatLE(sample, i * 4));
  return { type, value };
};
const colors = Object.keys(exrLinearColors) as ExrLinearColor[];
describe('EXR source color classification', () => {
  it.each(colors)('recognizes tagged %s and its matching adopted neutral', (color) => {
    const values = exrLinearColors[color].chromaticities;
    expect(resolveExrColor(attribute(values), attribute(values.slice(6), 'v2f'))).toEqual({
      colorSpace: color
    });
    expect(exrColorEncoding(color)).toMatch(/^RGB_.+_Rel_Lin$/);
  });
  it('requires review for missing metadata and only assumes sRGB when explicitly enabled', () => {
    expect(() => resolveExrColor(undefined)).toThrow(/missing chromaticities/);
    expect(resolveExrColor(undefined, undefined, true)).toEqual({
      colorSpace: 'linear-srgb',
      assumedColor: true
    });
  });
  it.each(colors)(
    'accepts explicit %s only for untagged files and validates its adopted neutral',
    (color) => {
      expect(
        resolveExrColor(
          undefined,
          attribute(exrLinearColors[color].chromaticities.slice(6), 'v2f'),
          color
        )
      ).toEqual({ colorSpace: color, assumedColor: true });
      expect(
        resolveExrColor(
          attribute(exrLinearColors['linear-rec2020'].chromaticities),
          undefined,
          color
        )
      ).toEqual({ colorSpace: 'linear-rec2020' });
    }
  );
  it('never substitutes an assumption for unsupported or malformed source metadata', () => {
    const values: number[] = [...exrLinearColors['linear-srgb'].chromaticities];
    values[0] = 0.7;
    for (const bad of [
      attribute(values),
      attribute([NaN, ...values.slice(1)]),
      attribute(values.slice(1)),
      attribute(values, 'string')
    ])
      expect(() => resolveExrColor(bad, undefined, true)).toThrow();
    expect(() =>
      resolveExrColor(
        attribute(exrLinearColors.acescg.chromaticities),
        attribute([0.3127, 0.329], 'v2f'),
        true
      )
    ).toThrow(/adopted neutral/);
  });
});

function info(color: ExrLinearColor, alpha = false): string {
  const model = exrLinearColors[color];
  return (
    `JPEG XL image, 4x4, 32-bit float (8 exponent bits) RGB${alpha ? '+Alpha' : ''}\nColor space: RGB\nTransfer function: Linear\n` +
    (color === 'acescg'
      ? 'White point: Custom (x=0.321680,y=0.337670)\nPrimaries: Custom - red(x=0.713000,y=0.293000), green(x=0.165000,y=0.830000), blue(x=0.128000,y=0.044000)\n'
      : `White point: D65\nPrimaries: ${model.primaries}\n`)
  );
}
describe('EXR JXL source color verification', () => {
  it.each(colors)('verifies %s in RGB or RGBA output and rejects relabeling', (color) => {
    for (const alpha of [false, true])
      expect(() => assertExrColorOutput(info(color, alpha), color)).not.toThrow();
    for (const other of colors.filter((value) => value !== color))
      expect(() => assertExrColorOutput(info(other), color)).toThrow(/primaries|white point/);
  });
  it('rejects integer precision, altered transfer curves, and incorrect custom primaries', () => {
    expect(() =>
      assertExrColorOutput(
        info('acescg').replace('32-bit float (8 exponent bits)', '16-bit'),
        'acescg'
      )
    ).toThrow();
    expect(() =>
      assertExrColorOutput(info('acescg').replace('Linear', 'sRGB'), 'acescg')
    ).toThrow();
    expect(() =>
      assertExrColorOutput(info('acescg').replace('0.713000', '0.714000'), 'acescg')
    ).toThrow();
  });
});
