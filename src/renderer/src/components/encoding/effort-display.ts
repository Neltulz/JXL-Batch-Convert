const effortNames = [
  'Lightning',
  'Thunder',
  'Falcon',
  'Cheetah',
  'Hare',
  'Wombat',
  'Squirrel',
  'Kitten',
  'Tortoise',
  'Glacier',
  'Tectonic Plate'
];

export function effortName(value: number): string {
  const index = Math.max(1, Math.min(11, Math.round(value))) - 1;
  return `${index + 1} · ${effortNames[index]}${index === 6 ? ' · Recommended' : ''}`;
}

/** Green at the default balance; red at either speed/compression extreme. */
export function effortColor(value: number): string {
  const effort = Math.max(1, Math.min(11, value));
  const hue = effort <= 7 ? ((effort - 1) / 6) * 120 : Math.max(0, ((10 - effort) / 3) * 120);
  return `hsl(${Number(hue.toFixed(1))} 75% 48%)`;
}
