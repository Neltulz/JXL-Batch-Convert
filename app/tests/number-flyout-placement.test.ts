import { expect, it } from 'vitest';
import { placeNumberFlyout } from '../src/renderer/src/components/ui/controls/number-flyout-placement';

const size = { width: 90, height: 36 };
const anchor = (left: number, top: number, width = 48) => ({
  left,
  top,
  width,
  height: 36,
  right: left + width,
  bottom: top + 36
});

it('prefers right automatically and switches left at the right edge', () => {
  const viewport = { width: 500, height: 300 };
  expect(placeNumberFlyout(anchor(200, 100), size, viewport).side).toBe('right');
  expect(placeNumberFlyout(anchor(444, 100), size, viewport)).toMatchObject({
    side: 'left',
    left: 348,
    top: 100,
    arrowY: 18
  });
});

it('uses below and then above when neither horizontal side fits', () => {
  const viewport = { width: 160, height: 300 };
  expect(placeNumberFlyout(anchor(56, 100), size, viewport)).toMatchObject({
    side: 'bottom',
    left: 35,
    top: 142,
    arrowX: 45
  });
  expect(placeNumberFlyout(anchor(56, 256), size, viewport)).toMatchObject({
    side: 'top',
    left: 35,
    top: 214,
    arrowX: 45
  });
});

it('falls back opposite the requested side before using a perpendicular side', () => {
  const viewport = { width: 500, height: 300 };
  expect(placeNumberFlyout(anchor(8, 100), size, viewport, 'left').side).toBe('right');
  expect(placeNumberFlyout(anchor(200, 8), size, viewport, 'top').side).toBe('bottom');
  expect(placeNumberFlyout(anchor(200, 256), size, viewport, 'bottom').side).toBe('top');
});

it('keeps a clamped horizontal arrow aimed at the field near a vertical viewport edge', () => {
  const result = placeNumberFlyout(anchor(200, 0), size, { width: 500, height: 300 });
  expect(result).toMatchObject({ side: 'right', top: 8, arrowY: 10 });
});

it('chooses the greatest visible space when no side fits and keeps the panel within bounds', () => {
  const result = placeNumberFlyout(anchor(80, 32), size, { width: 180, height: 100 });
  expect(result.side).toBe('left');
  expect(result.left).toBeGreaterThanOrEqual(8);
  expect(result.left + size.width).toBeLessThanOrEqual(172);
  expect(result.top).toBeGreaterThanOrEqual(8);
  expect(result.top + size.height).toBeLessThanOrEqual(92);
});
