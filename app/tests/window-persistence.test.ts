import { EventEmitter } from 'node:events';
import { mkdtemp } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, it, vi } from 'vitest';
import { parseWindowState, restoreWindowState } from '../src/main/window/state';
import { WindowStateStore } from '../src/main/window/state-store';
import { persistWindowState } from '../src/main/window/persistence';
import { removeTestDirectory } from './helpers/temp';

const primary = { x: 0, y: 0, width: 1920, height: 1080 };
it('restores normal bounds and maximized state on a monitor with negative coordinates', () => {
  const left = { ...primary, x: -1920 };
  const saved = { bounds: { x: -1800, y: 80, width: 1200, height: 800 }, maximized: true };
  expect(restoreWindowState(saved, [primary, left], primary)).toEqual(saved);
});
it('brings offscreen windows onto the primary monitor and fits smaller work areas', () => {
  const saved = { bounds: { x: 9000, y: 9000, width: 1600, height: 1000 }, maximized: false };
  const small = { x: 0, y: 0, width: 900, height: 650 };
  expect(restoreWindowState(saved, [small], small).bounds).toEqual(small);
  const restored = restoreWindowState(saved, [primary], primary);
  expect(restored.bounds).toMatchObject({ x: 160, y: 40 });
});
it('rejects invalid stored geometry without trusting malformed JSON values', () => {
  expect(
    parseWindowState({ bounds: { x: 0, y: 0, width: -5, height: 800 }, maximized: false })
  ).toBeUndefined();
  expect(
    parseWindowState({ bounds: { x: NaN, y: 0, width: 1200, height: 800 }, maximized: false })
  ).toBeUndefined();
  expect(restoreWindowState(undefined, [primary], primary).bounds).toMatchObject({
    width: 1440,
    height: 940
  });
});
it('writes each geometry change synchronously so a fresh main process restores it without a close event', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-window-test-'));
  try {
    const store = new WindowStateStore(join(directory, 'window-state.json'));
    const write = vi.spyOn(store, 'write');
    const window = new EventEmitter();
    const normal = { x: 100, y: 60, width: 1300, height: 850 };
    let maximized = false;
    let minimized = false;
    Object.assign(window, {
      isDestroyed: () => false,
      isMinimized: () => minimized,
      isMaximized: () => maximized,
      getNormalBounds: () => ({ ...normal })
    });
    const cleanup = persistWindowState(
      window as unknown as Parameters<typeof persistWindowState>[0],
      store
    );
    window.emit('move');
    window.emit('resize');
    expect(write).toHaveBeenCalledTimes(1);
    expect(new WindowStateStore(store.file).read()).toEqual({ bounds: normal, maximized: false });
    normal.x = 230;
    window.emit('move');
    maximized = true;
    window.emit('maximize');
    expect(new WindowStateStore(store.file).read()).toEqual({ bounds: normal, maximized: true });
    minimized = true;
    normal.x = -32000;
    window.emit('resize');
    expect(new WindowStateStore(store.file).read()?.bounds.x).toBe(230);
    cleanup();
    expect(window.eventNames()).toHaveLength(0);
  } finally {
    await removeTestDirectory(directory);
  }
});
