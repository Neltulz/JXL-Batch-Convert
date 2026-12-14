import { shortcutIndicator } from './shortcut-indicator';
import { qualityRecommendationColor } from './quality-slider';

type Anchor = { distance: number; x: number };
export type QualityGradientStop = { distance: number; percent: number; color: string };

/** Sample the same color scale as the slider at the indicator's exact positions. */
export function qualityGradientStops(
  anchors: readonly Anchor[],
  width: number
): QualityGradientStop[] {
  if (anchors.length < 2 || !Number.isFinite(width) || width <= 0) return [];
  const ordered = [...anchors];
  const stops: QualityGradientStop[] = [
    { distance: 5, percent: 0, color: qualityRecommendationColor(5) }
  ];
  for (let step = 200; step >= 0; step--) {
    const distance = step / 40;
    const x = shortcutIndicator(distance, ordered);
    if (x === null) continue;
    stops.push({
      distance,
      percent: Math.max(0, Math.min(100, (x / width) * 100)),
      color: qualityRecommendationColor(distance)
    });
  }
  stops.push({ distance: 0, percent: 100, color: qualityRecommendationColor(0) });
  return stops;
}

export function qualityGradient(anchors: readonly Anchor[], width: number): string | undefined {
  const stops = qualityGradientStops(anchors, width);
  if (!stops.length) return undefined;
  return `linear-gradient(to right, ${stops.map((stop) => `${stop.color} ${Number(stop.percent.toFixed(4))}%`).join(', ')})`;
}
