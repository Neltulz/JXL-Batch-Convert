import { clampSize } from '../resize/size';
export type WorkspaceMode = 'wide' | 'stacked' | 'compact';
export function workspaceMode(width: number): WorkspaceMode {
  return width >= 1320 ? 'wide' : width >= 900 ? 'stacked' : 'compact';
}
export function sidebarSizes(
  available: number,
  fileWidth: number,
  logWidth: number,
  mode: WorkspaceMode = 'wide'
) {
  const space = Math.max(mode === 'wide' ? 200 : 100, available - 360 - (mode === 'wide' ? 2 : 1));
  const files =
    mode === 'wide' ? clampSize(fileWidth, { min: 100, max: Math.min(10000, space - 100) }) : 0;
  const log = clampSize(logWidth, { min: 100, max: Math.min(10000, space - files) });
  return {
    files,
    log,
    fileBounds: { min: 100, max: Math.min(10000, space - log) },
    logBounds: { min: 100, max: Math.min(10000, space - files) }
  };
}
