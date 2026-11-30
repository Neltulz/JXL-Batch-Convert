import { expect, it } from 'vitest';
import { sidebarSizes, workspaceMode } from '../src/renderer/src/lib/layout/workspace';
it('chooses wide, stacked and collapsed layouts at stable breakpoints', () => {
  expect(workspaceMode(1320)).toBe('wide');
  expect(workspaceMode(1319)).toBe('stacked');
  expect(workspaceMode(900)).toBe('stacked');
  expect(workspaceMode(899)).toBe('compact');
});
it('reserves center space and two one-pixel dividers when sidebars are wide', () => {
  for (const available of [1320, 1600, 2000]) {
    const result = sidebarSizes(available, 10000, 10000);
    expect(result.files).toBeGreaterThanOrEqual(280);
    expect(result.log).toBeGreaterThanOrEqual(260);
    expect(available - result.files - result.log - 2).toBeGreaterThanOrEqual(360);
    expect(result.fileBounds.max + result.log + 2 + 360).toBe(available);
  }
  const stacked = sidebarSizes(1000, 900, 900, 'stacked');
  expect(stacked.files).toBe(0);
  expect(stacked.log).toBe(639);
});
