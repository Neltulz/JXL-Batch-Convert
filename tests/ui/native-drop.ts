import type { AuthorizedDrop } from '../../src/shared/types';

type DropEvent = { payload: { type: 'enter' | 'over' | 'drop' | 'leave'; position: { x: number; y: number }; paths?: string[] } };
const listeners = new Set<(event: DropEvent) => void>();
const authorizedListeners = new Set<(event: { payload: AuthorizedDrop }) => void>();
export async function listen(listener: (event: DropEvent) => void): Promise<() => void> {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
export function emit(payload: DropEvent['payload']): void {
  for (const listener of listeners) listener({ payload });
}
export function countListeners(): number { return listeners.size; }
export async function listenAuthorizedDrop(name: string, listener: (event: { payload: AuthorizedDrop }) => void): Promise<() => void> {
  if (name !== 'jxl://authorized-drop') throw new Error(`Unexpected drop event: ${name}`);
  authorizedListeners.add(listener);
  return () => authorizedListeners.delete(listener);
}
export function emitAuthorizedDrop(payload: AuthorizedDrop): void {
  for (const listener of authorizedListeners) listener({ payload });
}
export function countAuthorizedListeners(): number { return authorizedListeners.size; }
