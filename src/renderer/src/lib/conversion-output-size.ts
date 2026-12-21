import type { ConversionResult } from '../../../shared/types';
import { bytes } from './format';

/** Format the measured size change consistently for current and saved logs. */
export function conversionOutputSize(result: ConversionResult): string {
  const { inputBytes, outputBytes } = result;
  if (inputBytes === undefined || outputBytes === undefined) return 'Converted';
  const sizes = bytes(inputBytes) + ' → ' + bytes(outputBytes);
  if (inputBytes <= 0 || outputBytes === inputBytes) return sizes;
  const change = Math.abs(inputBytes - outputBytes);
  const amount = 100 * change / inputBytes;
  const percent = amount < 0.1 ? '<0.1' : amount.toLocaleString(undefined, { maximumFractionDigits: 1 });
  return (inputBytes > outputBytes ? 'Saved ' : 'Larger by ') + bytes(change) + ' (' +
    percent + '%) · ' + sizes;
}
