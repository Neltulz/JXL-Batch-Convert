import { createHash, randomUUID } from 'node:crypto';
import { existsSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import type { ArchivedQueue, ConversionResult } from '../../shared/types';

/** Persistent sidebar dismissals; recovery checkpoints and archives remain intact. */
export class QueueHistoryVisibility {
  private results = new Set<string>();
  private archives = new Set<string>();
  constructor(private readonly file: string) {
    try {
      if (!existsSync(file)) return;
      const data = JSON.parse(readFileSync(file, 'utf8'));
      if (Array.isArray(data.results))
        this.results = new Set(
          data.results.filter(
            (v: unknown): v is string => typeof v === 'string' && /^[a-f0-9]{64}$/.test(v)
          )
        );
      if (Array.isArray(data.archives))
        this.archives = new Set(
          data.archives.filter((v: unknown): v is string => typeof v === 'string')
        );
    } catch {
      /* Unreadable visibility data must never hide recovery information. */
    }
  }
  private key(id: string, result: ConversionResult): string {
    return createHash('sha256')
      .update(JSON.stringify([id, result]))
      .digest('hex');
  }
  visibleResults(results: Record<string, ConversionResult>): ConversionResult[] {
    return Object.entries(results)
      .filter(([id, result]) => !this.results.has(this.key(id, result)))
      .map(([, result]) => result);
  }
  visibleArchives(archives: ArchivedQueue[]): ArchivedQueue[] {
    return archives.filter((archive) => !this.archives.has(archive.path));
  }
  clearResults(results: Record<string, ConversionResult>): void {
    const next = new Set(this.results);
    for (const [id, result] of Object.entries(results)) next.add(this.key(id, result));
    this.write(next, this.archives);
    this.results = next;
  }
  clearArchives(archives: ArchivedQueue[]): void {
    const next = new Set(this.archives);
    for (const archive of archives) next.add(archive.path);
    this.write(this.results, next);
    this.archives = next;
  }
  private write(results: Set<string>, archives: Set<string>): void {
    const temp = `${this.file}.${randomUUID()}.tmp`;
    try {
      writeFileSync(temp, JSON.stringify({ results: [...results], archives: [...archives] }), {
        flag: 'wx'
      });
      renameSync(temp, this.file);
    } catch (error) {
      try {
        unlinkSync(temp);
      } catch {
        /* no temporary file */
      }
      throw error;
    }
  }
}
