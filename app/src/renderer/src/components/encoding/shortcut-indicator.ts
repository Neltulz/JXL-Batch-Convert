/** Interpolate between segment centers, ordered from largest distance to smallest. */
export function shortcutIndicator(
  distance: number,
  anchors: { distance: number; x: number }[]
): number | null {
  if (!anchors.length) return null;
  if (distance >= anchors[0].distance) return anchors[0].x;
  for (let i = 1; i < anchors.length; i++) {
    const previous = anchors[i - 1];
    const next = anchors[i];
    if (distance >= next.distance) {
      const fraction = (previous.distance - distance) / (previous.distance - next.distance);
      return previous.x + (next.x - previous.x) * fraction;
    }
  }
  return anchors[anchors.length - 1].x;
}

/** Inverse of shortcutIndicator, clamped to an endpoint. */
export function distanceAtIndicator(
  x: number,
  anchors: { distance: number; x: number }[]
): number | null {
  if (!anchors.length) return null;
  if (x < anchors[0].x) return anchors[0].distance;
  for (let i = 1; i < anchors.length; i++) {
    const previous = anchors[i - 1];
    const next = anchors[i];
    if (x < next.x && next.x > previous.x) {
      return (
        previous.distance +
        ((next.distance - previous.distance) * (x - previous.x)) / (next.x - previous.x)
      );
    }
  }
  return anchors[anchors.length - 1].distance;
}
