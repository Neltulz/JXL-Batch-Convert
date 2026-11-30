export interface WindowBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}
export interface SavedWindowState {
  bounds: WindowBounds;
  maximized: boolean;
}
export const minimumWindowSize = { width: 480, height: 500 };

export function parseWindowState(value: unknown): SavedWindowState | undefined {
  if (!value || typeof value !== 'object') return;
  const state = value as Record<string, unknown>;
  if (typeof state.maximized !== 'boolean' || !state.bounds || typeof state.bounds !== 'object')
    return;
  const bounds = state.bounds as Record<string, unknown>;
  if (
    !['x', 'y', 'width', 'height'].every(
      (key) => typeof bounds[key] === 'number' && Number.isSafeInteger(bounds[key])
    )
  )
    return;
  if (Number(bounds.width) <= 0 || Number(bounds.height) <= 0) return;
  return {
    bounds: {
      x: Number(bounds.x),
      y: Number(bounds.y),
      width: Number(bounds.width),
      height: Number(bounds.height)
    },
    maximized: state.maximized
  };
}

export function restoreWindowState(
  saved: SavedWindowState | undefined,
  workAreas: WindowBounds[],
  primary: WindowBounds
): SavedWindowState {
  const previous = saved?.bounds;
  let area = primary;
  if (previous) {
    let bestOverlap = 0;
    for (const candidate of workAreas) {
      const overlap =
        Math.max(
          0,
          Math.min(previous.x + previous.width, candidate.x + candidate.width) -
            Math.max(previous.x, candidate.x)
        ) *
        Math.max(
          0,
          Math.min(previous.y + previous.height, candidate.y + candidate.height) -
            Math.max(previous.y, candidate.y)
        );
      if (overlap > bestOverlap) {
        bestOverlap = overlap;
        area = candidate;
      }
    }
  }
  const width = Math.min(area.width, Math.max(minimumWindowSize.width, previous?.width ?? 1440));
  const height = Math.min(area.height, Math.max(minimumWindowSize.height, previous?.height ?? 940));
  const visible =
    previous &&
    workAreas.some(
      (display) =>
        previous.x < display.x + display.width &&
        previous.x + previous.width > display.x &&
        previous.y < display.y + display.height &&
        previous.y + previous.height > display.y
    );
  const x = visible
    ? Math.max(area.x, Math.min(previous!.x, area.x + area.width - width))
    : area.x + Math.floor((area.width - width) / 2);
  const y = visible
    ? Math.max(area.y, Math.min(previous!.y, area.y + area.height - height))
    : area.y + Math.floor((area.height - height) / 2);
  return { bounds: { x, y, width, height }, maximized: saved?.maximized ?? false };
}
