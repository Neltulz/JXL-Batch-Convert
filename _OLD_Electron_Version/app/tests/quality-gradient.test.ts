import { expect, it } from 'vitest';
import { qualityGradientStops } from '../src/renderer/src/components/encoding/quality-gradient';
import { qualityRecommendationColor } from '../src/renderer/src/components/encoding/quality-slider';
import { shortcutIndicator } from '../src/renderer/src/components/encoding/shortcut-indicator';

it.each([
  [
    { distance: 5, x: 10 },
    { distance: 3, x: 20 },
    { distance: 2, x: 30 },
    { distance: 1.5, x: 40 },
    { distance: 1, x: 50 },
    { distance: 0.5, x: 60 },
    { distance: 0.1, x: 70 },
    { distance: 0, x: 90 }
  ],
  [
    { distance: 5, x: 12.5 },
    { distance: 1, x: 37.5 },
    { distance: 0.1, x: 62.5 },
    { distance: 0, x: 87.5 }
  ]
])('matches slider colors at indicator positions for visible shortcuts', (...anchors) => {
  const stops = qualityGradientStops(anchors, 100);
  for (const distance of [5, 3, 2, 1.5, 1, 0.5, 0.1, 0]) {
    const stop = stops.find(
      (entry) =>
        entry.distance === distance && entry.percent === shortcutIndicator(distance, anchors)
    )!;
    expect(stop, `distance ${distance}`).toBeDefined();
    expect(stop.color).toBe(qualityRecommendationColor(distance));
  }
  for (let i = 1; i < stops.length; i++)
    expect(stops[i].percent).toBeGreaterThanOrEqual(stops[i - 1].percent);
});

it('waits for usable measurements', () => {
  expect(qualityGradientStops([], 100)).toEqual([]);
  expect(
    qualityGradientStops(
      [
        { distance: 5, x: 0 },
        { distance: 0, x: 10 }
      ],
      0
    )
  ).toEqual([]);
});
