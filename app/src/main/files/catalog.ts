import { stat, realpath } from 'node:fs/promises';
import { basename, dirname, extname, isAbsolute } from 'node:path';
import { randomUUID } from 'node:crypto';
import type { InputFile } from '../../shared/types';

import { imageExtensions } from '../../shared/formats';
export { imageExtensions } from '../../shared/formats';
export class FileCatalog {
  private files = new Map<string, InputFile>();
  async add(paths: string[]): Promise<InputFile[]> {
    const added: InputFile[] = [];
    for (const input of paths) {
      if (!isAbsolute(input) || !imageExtensions.includes(extname(input).slice(1).toLowerCase()))
        continue;
      const filePath = await realpath(input);
      const info = await stat(filePath);
      if (!info.isFile()) continue;
      let file = [...this.files.values()].find(
        (entry) => entry.path.toLowerCase() === filePath.toLowerCase()
      );
      if (!file) {
        file = {
          id: randomUUID(),
          path: filePath,
          name: basename(filePath),
          directory: dirname(filePath),
          extension: extname(filePath),
          size: info.size
        };
        this.files.set(file.id, file);
      }
      if (!added.some((entry) => entry.id === file.id)) added.push(file);
    }
    return added;
  }
  resolve(ids: string[]): InputFile[] {
    return [...new Set(ids)].map((id) => {
      const file = this.files.get(id);
      if (!file) throw new Error('An input file is no longer available. Add it again.');
      return { ...file };
    });
  }
}
