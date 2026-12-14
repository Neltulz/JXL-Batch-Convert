type DropEvent = { payload: { type: 'enter' | 'over' | 'drop' | 'leave'; position: { x: number; y: number }; paths?: string[] } };
const listeners = new Set<(event: DropEvent) => void>();
export async function listen(listener: (event: DropEvent) => void): Promise<() => void> {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
export function emit(payload: DropEvent['payload']): void {
  for (const listener of listeners) listener({ payload });
}
export function countListeners(): number { return listeners.size; }
