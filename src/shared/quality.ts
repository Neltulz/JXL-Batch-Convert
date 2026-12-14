/** The quality mapping used by the bundled libjxl 0.13 encoder. */
export function distanceFromQuality(quality: number): number {
  if (quality >= 100) return 0;
  if (quality >= 30) return 0.1 + (100 - quality) * 0.09;
  return (53 / 3000) * quality ** 2 - (23 / 20) * quality + 25;
}

export function qualityFromDistance(distance: number): number {
  if (distance <= 0) return 100;
  // cjxl's quality mapping jumps from 0 at quality 100 to above 0.1 for
  // values below 100. Do not display a lossy distance as lossless quality 100.
  if (distance <= 0.1) return 99.9;
  let low = 0;
  let high = 100;
  for (let i = 0; i < 40; i++) {
    const middle = (low + high) / 2;
    if (distanceFromQuality(middle) > distance) low = middle;
    else high = middle;
  }
  return Math.min(99.9, Math.round(((low + high) / 2) * 10) / 10);
}
