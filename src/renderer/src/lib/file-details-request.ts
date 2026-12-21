import type { FileDetails } from '../../../shared/types';

// The native metadata service admits two workers. Queue visible cards here so
// visible cards do not lose animation labels to a transient busy error.
const waiting: Array<() => void> = [];
let active = 0;

function pump(): void {
  while (active < 2 && waiting.length) {
    active++;
    waiting.shift()!();
  }
}

async function load(fileId: string, isCurrent: () => boolean): Promise<FileDetails> {
  for (let attempt = 0; ; attempt++) {
    if (!isCurrent()) throw new Error('File details request cancelled');
    try {
      return await window.desktop.getFileDetails(fileId);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (!message.includes('Metadata inspection is busy') || attempt >= 5) throw error;
      await new Promise<void>((resolve) => setTimeout(resolve, 150 * (attempt + 1)));
    }
  }
}

export function requestFileDetails(fileId: string, isCurrent: () => boolean): Promise<FileDetails> {
  return new Promise((resolve, reject) => {
    waiting.push(() => {
      if (!isCurrent()) {
        active--;
        reject(new Error('File details request cancelled'));
        pump();
        return;
      }
      load(fileId, isCurrent).then(resolve, reject).finally(() => {
        active--;
        pump();
      });
    });
    pump();
  });
}
