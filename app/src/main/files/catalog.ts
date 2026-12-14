import { stat, realpath, readdir, lstat } from 'node:fs/promises';
import { basename, dirname, extname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { randomUUID } from 'node:crypto';
import type { InputFile, IntakeResult, OriginalReview } from '../../shared/types';

import { imageExtensions } from '../../shared/formats';
import { inputErrorMessage } from './input-errors';
import { retryLocked } from '../conversion/retry';
import { inspectAlphaChannel } from './alpha-metadata';
export { imageExtensions } from '../../shared/formats';
export class FileCatalog {
  private files = new Map<string, InputFile>();
  async add(paths: string[]): Promise<InputFile[]> {
    const added: InputFile[] = [];
    for (const input of paths) {
      if (!isAbsolute(input) || !imageExtensions.includes(extname(input).slice(1).toLowerCase()))
        continue;
      const filePath = await realpath(input);
      const info = await stat(filePath, { bigint: true });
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
          size: Number(info.size),
          sourceTimes: {
            accessNs: String(info.atimeNs),
            modifiedNs: String(info.mtimeNs),
            inode: String(info.ino),
            size: Number(info.size)
          },
          alphaChannel: await inspectAlphaChannel(filePath).catch(() => undefined)
        };
        this.files.set(file.id, file);
      } else {
        // Re-adding a path refreshes the cached fact if the source changed.
        file = {
          ...file,
          size: Number(info.size),
          sourceTimes:
            file.sourceTimes &&
            file.sourceTimes.inode === String(info.ino) &&
            file.sourceTimes.modifiedNs === String(info.mtimeNs) &&
            file.sourceTimes.size === Number(info.size)
              ? file.sourceTimes
              : {
                  accessNs: String(info.atimeNs),
                  modifiedNs: String(info.mtimeNs),
                  inode: String(info.ino),
                  size: Number(info.size)
                },
          alphaChannel: await inspectAlphaChannel(filePath).catch(() => undefined)
        };
        this.files.set(file.id, file);
      }
      if (!added.some((entry) => entry.id === file.id)) added.push(file);
    }
    return added;
  }
  async intake(
    paths: string[],
    options: {
      signal?: AbortSignal;
      exclude?: string[];
      excludeNames?: string[];
      isGenerated?: (path: string) => boolean;
    } = {}
  ): Promise<IntakeResult> {
    const result: IntakeResult = { files: [], errors: [], cancelled: false };
    const signal = options.signal ?? new AbortController().signal;
    const read = <T>(operation: () => Promise<T>) => retryLocked(operation, signal);
    const visited = new Set<string>();
    const seenFiles = new Set<string>();
    let limitReached = false;
    const excluded = (options.exclude ?? []).map((path) => resolve(path).toLowerCase());
    const walk = async (input: string, root: string): Promise<void> => {
      if (limitReached) return;
      if (options.signal?.aborted) {
        result.cancelled = true;
        return;
      }
      try {
        if (!isAbsolute(input)) throw new Error('Path must be absolute.');
        const info = await read(() => lstat(input));
        if (info.isSymbolicLink()) return;
        if (info.isDirectory()) {
          if (
            input !== root &&
            options.excludeNames?.some(
              (name) => name.toLowerCase() === basename(input).toLowerCase()
            )
          )
            return;
          const canonical = await read(() => realpath(input));
          const key = canonical.toLowerCase();
          if (visited.has(key)) return;
          // An output directory equal to the selected root must not hide the entire input.
          if (input !== root && excluded.some((dir) => key === dir || key.startsWith(dir + sep)))
            return;
          visited.add(key);
          for (const entry of await read(() => readdir(input))) {
            await walk(join(input, entry), root);
            if (result.cancelled || limitReached) break;
          }
        } else if (
          info.isFile() &&
          imageExtensions.includes(extname(input).slice(1).toLowerCase())
        ) {
          const canonical = await read(() => realpath(input));
          if (input !== root && options.isGenerated?.(canonical)) return;
          const existing = [...this.files.values()].find(
            (entry) => entry.path.toLowerCase() === canonical.toLowerCase()
          );
          if (existing && seenFiles.has(existing.id)) return;
          if (result.files.length >= 10000) {
            result.errors.push({ path: input, message: 'Input limit of 10,000 files reached.' });
            limitReached = true;
            return;
          }
          const files = await read(() => this.add([input]));
          for (const file of files)
            if (!seenFiles.has(file.id)) {
              seenFiles.add(file.id);
              const rootInfo = await read(() => lstat(root));
              const relativeDirectory = rootInfo.isDirectory()
                ? relative(await read(() => realpath(root)), file.directory)
                : '';
              const updated = { ...file, relativeDirectory };
              this.files.set(file.id, updated);
              result.files.push(updated);
            }
        }
      } catch (error) {
        if (signal.aborted) {
          result.cancelled = true;
          return;
        }
        result.errors.push({
          path: input,
          message: inputErrorMessage(error)
        });
      }
    };
    for (const path of paths) {
      await walk(path, path);
      if (result.cancelled || limitReached) break;
    }
    return result;
  }
  relocate(id: string, path: string): void {
    const file = this.files.get(id);
    if (file)
      this.files.set(id, {
        ...file,
        path,
        name: basename(path),
        directory: dirname(path),
        extension: extname(path)
      });
  }
  applyOriginalReview(review: OriginalReview): void {
    for (const file of [...this.files.values()]) {
      if (file.id !== review.fileId && file.path.toLowerCase() !== review.sourcePath.toLowerCase())
        continue;
      if (review.status === 'moved' && review.destinationPath)
        this.relocate(file.id, review.destinationPath);
      if (review.stagingPath && review.status !== 'recycled')
        this.relocate(file.id, review.stagingPath);
      if (
        review.status === 'deleted' ||
        review.status === 'recycled' ||
        review.status === 'archived'
      )
        this.remove(file.id);
    }
  }
  setRelativeDirectory(id: string, relativeDirectory: string): void {
    const file = this.files.get(id);
    if (file) this.files.set(id, { ...file, relativeDirectory });
  }
  setColorInterpretation(id: string, colorInterpretation: InputFile['colorInterpretation']): void {
    const file = this.files.get(id);
    if (file) this.files.set(id, { ...file, colorInterpretation });
  }
  setEncodingOverrides(id: string, encodingOverrides: InputFile['encodingOverrides']): void {
    const file = this.files.get(id);
    if (file) this.files.set(id, { ...file, encodingOverrides });
  }
  setReviewedSourceIdentity(
    id: string,
    reviewedSourceIdentity: InputFile['reviewedSourceIdentity']
  ): void {
    const file = this.files.get(id);
    if (file) this.files.set(id, { ...file, reviewedSourceIdentity });
  }
  setExrSelection(id: string, exrSelection: InputFile['exrSelection']): void {
    const file = this.files.get(id);
    if (file) this.files.set(id, { ...file, exrSelection });
  }
  remove(id: string): void {
    this.files.delete(id);
  }
  resolve(ids: string[]): InputFile[] {
    return [...new Set(ids)].map((id) => {
      const file = this.files.get(id);
      if (!file) throw new Error('An input file is no longer available. Add it again.');
      return { ...file };
    });
  }
}
