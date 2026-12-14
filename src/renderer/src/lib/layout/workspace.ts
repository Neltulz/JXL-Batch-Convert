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
  const space = Math.max(mode === 'wide' ? 540 : 260, available - 360 - (mode === 'wide' ? 2 : 1));
  const files =
    mode === 'wide' ? clampSize(fileWidth, { min: 280, max: Math.min(10000, space - 260) }) : 0;
  const log = clampSize(logWidth, { min: 260, max: Math.min(10000, space - files) });
  return {
    files,
    log,
    fileBounds: { min: 280, max: Math.min(10000, space - log) },
    logBounds: { min: 260, max: Math.min(10000, space - files) }
  };
}
