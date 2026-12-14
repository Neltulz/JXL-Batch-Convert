import { qualityFromDistance } from '../../../../shared/quality';

/** The slider stops at distance 5; the numeric inputs retain their wider range. */
export const MAX_SLIDER_DISTANCE = 5;
// Inverse of libjxl's quality mapping in the 30–100 range, without display rounding.
export const MIN_SLIDER_QUALITY = 100 - (MAX_SLIDER_DISTANCE - 0.1) / 0.09;

/** Alpha-distance scale: lossless alpha is green and greater loss trends red. */
export function distanceColor(distance: number): string {
  const hue =
    distance <= 1.5 ? 120 - (distance / 1.5) * 60 : Math.max(0, 60 - ((distance - 1.5) / 3.5) * 60);
  return `hsl(${Number(hue.toFixed(1))} 75% 48%)`;
}

/** Quality preset tradeoffs: High is green; both extremes trend toward warning colors. */
export function qualityRecommendationColor(distance: number): string {
  const stops = [
    { distance: 0, hue: 15 },
    { distance: 0.1, hue: 55 },
    { distance: 0.5, hue: 85 },
    { distance: 1, hue: 120 },
    { distance: 1.5, hue: 60 },
    { distance: 5, hue: 0 }
  ];
  const value = Math.max(0, Math.min(5, distance));
  const upper = stops.findIndex((stop) => stop.distance >= value);
  if (upper <= 0) return `hsl(${stops[0].hue} 75% 48%)`;
  const before = stops[upper - 1];
  const after = stops[upper];
  const hue =
    before.hue +
    ((after.hue - before.hue) * (value - before.distance)) / (after.distance - before.distance);
  return `hsl(${Number(hue.toFixed(1))} 75% 48%)`;
}

/** Cubic scale devotes more slider travel to the high-quality end. */
export function qualityFromPosition(position: number): number {
  const normalized = Math.max(0, Math.min(100, position)) / 100;
  return MIN_SLIDER_QUALITY + (100 - MIN_SLIDER_QUALITY) * (1 - (1 - normalized) ** 3);
}

export function positionFromQuality(quality: number): number {
  const normalized =
    (Math.max(MIN_SLIDER_QUALITY, Math.min(100, quality)) - MIN_SLIDER_QUALITY) /
    (100 - MIN_SLIDER_QUALITY);
  return 100 * (1 - Math.cbrt(1 - normalized));
}

/** Snap to the closest preset within a small fraction of the full slider track. */
export function snapDistance(
  position: number,
  presets: { distance: number; snapRadius?: number }[],
  threshold = 1.5
): number | null {
  let best: number | null = null;
  let bestGap = Infinity;
  for (const preset of presets) {
    const presetPosition =
      preset.distance >= MAX_SLIDER_DISTANCE
        ? 0
        : positionFromQuality(qualityFromDistance(preset.distance));
    const gap = Math.abs(position - presetPosition);
    if (gap <= (preset.snapRadius ?? threshold) && gap < bestGap) {
      best = preset.distance;
      bestGap = gap;
    }
  }
  return best;
}
