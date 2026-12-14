import { settingsSchema } from '../../shared/settings-schema';
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';
import { randomUUID } from 'node:crypto';
import { defaultSettings } from '../../shared/settings';
import type { Settings } from '../../shared/types';
import { migrateFolderDefaults, migrateSettings } from './migrate';
import { availableParallelism } from 'node:os';
import { recommendedJobCount } from '../../shared/cpu-recommendations';

export class SettingsStore {
  private current: Settings;
  private writes: Promise<void> = Promise.resolve();
  warning?: string;
  constructor(
    readonly file: string,
    private readonly defaultEncoder: string,
    private readonly recommendedJobs = recommendedJobCount(availableParallelism())
  ) {
    this.current = { ...defaultSettings(defaultEncoder), maxJobs: this.recommendedJobs };
  }
  async load(): Promise<void> {
    try {
      const loaded = JSON.parse(await readFile(this.file, 'utf8'));
      this.current = settingsSchema.parse(migrateFolderDefaults(migrateSettings(loaded)));
      if (loaded && typeof loaded === 'object' && loaded.folderDefaultsVersion !== 1) {
        try {
          await this.save(this.current);
        } catch {
          this.warning =
            'Updated folder defaults could not be saved; saved settings were preserved.';
        }
      }
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') {
        this.warning =
          'Could not read saved settings. Defaults loaded; the original file was preserved.';
      }
    }
  }
  get(): Settings {
    return { ...this.current };
  }
  async save(value: unknown): Promise<Settings> {
    const settings = settingsSchema.parse(value);
    const write = this.writes
      .catch(() => {})
      .then(async () => {
        await mkdir(dirname(this.file), { recursive: true });
        const temporary = `${this.file}.${randomUUID()}.tmp`;
        await writeFile(temporary, JSON.stringify(settings, null, 2), 'utf8');
        await rename(temporary, this.file);
        this.current = settings;
        this.warning = undefined;
      });
    this.writes = write;
    await write;
    return this.get();
  }
  reset(): Promise<Settings> {
    return this.save({ ...defaultSettings(this.defaultEncoder), maxJobs: this.recommendedJobs });
  }
}
