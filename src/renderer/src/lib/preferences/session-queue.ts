// Only opaque, in-process catalog IDs are stored. They are not file grants and
// must be resolved by the backend before being displayed or used.
const key = 'jxl-batch-convert.session-queue';
const idPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const limit = 10_000;
export type SessionQueue = { fileIds: string[]; selectedId: string | null };

export function readSessionQueue(): SessionQueue {
  try {
    const saved: unknown = JSON.parse(sessionStorage.getItem(key) ?? 'null');
    if (saved && typeof saved === 'object') {
      const value = saved as { fileIds?: unknown; selectedId?: unknown };
      if (Array.isArray(value.fileIds) && value.fileIds.length <= limit && value.fileIds.every((id) => typeof id === 'string' && idPattern.test(id))) {
        const fileIds = [...new Set(value.fileIds as string[])];
        const selectedId = typeof value.selectedId === 'string' && fileIds.includes(value.selectedId) ? value.selectedId : null;
        return { fileIds, selectedId };
      }
    }
  } catch {
    // Malformed data and unavailable storage must not prevent startup.
  }
  return { fileIds: [], selectedId: null };
}

export function saveSessionQueue(fileIds: string[], selectedId: string): void {
  try {
    const validIds = [...new Set(fileIds.filter((id) => idPattern.test(id)))].slice(0, limit);
    sessionStorage.setItem(key, JSON.stringify({ fileIds: validIds, selectedId: validIds.includes(selectedId) ? selectedId : null }));
  } catch {
    // The live queue remains usable even if session storage is unavailable.
  }
}
