import type { BrowserWindow } from 'electron';
import type { WindowStateStore } from './state-store';

export function persistWindowState(
  window: Pick<
    BrowserWindow,
    | 'on'
    | 'once'
    | 'removeListener'
    | 'isDestroyed'
    | 'isMinimized'
    | 'isMaximized'
    | 'getNormalBounds'
  >,
  store: Pick<WindowStateStore, 'write'>
): () => void {
  let lastSaved = '';
  const save = (): void => {
    if (window.isDestroyed() || window.isMinimized()) return;
    const state = { bounds: window.getNormalBounds(), maximized: window.isMaximized() };
    const serialized = JSON.stringify(state);
    if (serialized === lastSaved) return;
    try {
      store.write(state);
      lastSaved = serialized;
    } catch (error) {
      console.warn('Could not save window state:', error);
    }
  };
  const cleanup = (): void => {
    window.removeListener('move', save);
    window.removeListener('resize', save);
    window.removeListener('maximize', save);
    window.removeListener('unmaximize', save);
    window.removeListener('close', save);
    window.removeListener('closed', cleanup);
  };
  window.on('move', save);
  window.on('resize', save);
  window.on('maximize', save);
  window.on('unmaximize', save);
  window.on('close', save);
  window.once('closed', cleanup);
  return cleanup;
}
