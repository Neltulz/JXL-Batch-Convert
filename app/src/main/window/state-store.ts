import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { dirname } from 'node:path';
import { parseWindowState, type SavedWindowState } from './state';

export class WindowStateStore {
  constructor(readonly file: string) {}
  read(): SavedWindowState | undefined {
    try {
      return parseWindowState(JSON.parse(readFileSync(this.file, 'utf8')));
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT')
        console.warn('Could not read window state; using default bounds.');
      return undefined;
    }
  }
  write(state: SavedWindowState): void {
    mkdirSync(dirname(this.file), { recursive: true });
    // Synchronous and atomic: a main-process HMR restart can terminate Electron
    // without waiting for close hooks, a debounce timer, or async writes.
    const temporary = `${this.file}.tmp`;
    writeFileSync(temporary, JSON.stringify(state), 'utf8');
    renameSync(temporary, this.file);
  }
}
