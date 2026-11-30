import { defaultSettings } from '../../../shared/settings';
import { cacheLogPanelWidth, readLogPanelWidth } from './preferences/log-panel';
import type {
  AppInfo,
  BatchSummary,
  ConversionEvent,
  InputFile,
  Settings
} from '../../../shared/types';

export interface LogEntry {
  id: number;
  level: string;
  message: string;
}
export class AppController {
  settings = $state<Settings>(defaultSettings());
  info = $state<AppInfo>({
    title: 'JXL Batch Convert',
    version: '',
    settingsPath: '',
    encoderExists: true
  });
  files = $state<InputFile[]>([]);
  statuses = $state<Record<string, string>>({});
  selectedId = $state('');
  logs = $state<LogEntry[]>([]);
  ready = $state(false);
  running = $state(false);
  cancelling = $state(false);
  completed = $state(0);
  total = $state(0);
  summary = $state<BatchSummary | null>(null);
  error = $state('');
  private nextLog = 0;
  private saveQueue = Promise.resolve();
  constructor() {
    this.settings.logPanelWidth = readLogPanelWidth(this.settings.logPanelWidth);
  }
  private addLog(level: string, message: string): void {
    this.logs = [...this.logs.slice(-999), { id: this.nextLog++, level, message }];
  }
  async perform<T>(action: () => Promise<T>): Promise<T | undefined> {
    try {
      return await action();
    } catch (error) {
      this.error = error instanceof Error ? error.message : 'Operation failed.';
      return undefined;
    }
  }
  async initialize(): Promise<void> {
    await this.perform(async () => {
      const initial = await window.desktop.bootstrap();
      this.settings = {
        ...initial.settings,
        logPanelWidth: readLogPanelWidth(initial.settings.logPanelWidth)
      };
      this.info = initial.info;
      this.error = initial.info.warning ?? '';
      this.ready = true;
    });
  }
  updateSettings(settings: Settings): void {
    cacheLogPanelWidth(settings.logPanelWidth);
    this.settings = settings;
    this.saveQueue = this.saveQueue.then(async () => {
      await this.perform(() => window.desktop.saveSettings(settings));
    });
  }
  async addFiles(): Promise<void> {
    await this.perform(async () => this.mergeFiles(await window.desktop.selectFiles()));
  }
  async dropFiles(files: File[]): Promise<void> {
    await this.perform(async () => this.mergeFiles(await window.desktop.addDroppedFiles(files)));
  }
  private mergeFiles(files: InputFile[]): void {
    this.files = [...new Map([...this.files, ...files].map((file) => [file.id, file])).values()];
    if (!files.length) this.error = 'No supported images were added.';
  }
  removeSelected(): void {
    this.removeFile(this.selectedId);
  }
  removeFile(id: string): void {
    if (this.running) return;
    this.files = this.files.filter((file) => file.id !== id);
    if (this.selectedId === id) this.selectedId = '';
    const statuses = { ...this.statuses };
    delete statuses[id];
    this.statuses = statuses;
  }
  clearFiles(): void {
    this.files = [];
    this.selectedId = '';
    this.statuses = {};
  }
  async selectEncoder(): Promise<void> {
    await this.perform(async () => {
      const file = await window.desktop.selectEncoder();
      if (file) {
        this.updateSettings({ ...this.settings, cjxlPath: file });
        this.info = { ...this.info, encoderExists: true };
      }
    });
  }
  async selectOutput(): Promise<void> {
    await this.perform(async () => {
      const directory = await window.desktop.selectOutputDirectory();
      if (directory) this.updateSettings({ ...this.settings, outputDir: directory });
    });
  }
  setOutputToSelected(): void {
    const file = this.files.find((file) => file.id === this.selectedId);
    if (file) this.updateSettings({ ...this.settings, outputDir: file.directory });
    else this.error = 'Select an input file first.';
  }
  async resetSettings(): Promise<void> {
    if (!window.confirm('Reset all settings to their defaults?')) return;
    await this.saveQueue;
    await this.perform(async () => {
      this.settings = await window.desktop.resetSettings();
      cacheLogPanelWidth(this.settings.logPanelWidth);
      this.info = (await window.desktop.bootstrap()).info;
    });
  }
  async importSettings(): Promise<void> {
    await this.saveQueue;
    await this.perform(async () => {
      const imported = await window.desktop.importSettings();
      if (imported) {
        this.settings = imported;
        cacheLogPanelWidth(imported.logPanelWidth);
        this.info = (await window.desktop.bootstrap()).info;
      }
    });
  }
  async start(): Promise<void> {
    if (this.running || !this.files.length) return;
    this.error = '';
    this.summary = null;
    this.statuses = {};
    this.completed = 0;
    this.total = this.files.length;
    this.running = true;
    this.cancelling = false;
    try {
      await this.saveQueue;
      await window.desktop.startBatch({
        fileIds: this.files.map((file) => file.id),
        settings: $state.snapshot(this.settings)
      });
    } catch (error) {
      this.running = false;
      this.error = error instanceof Error ? error.message : 'Could not start conversion.';
    }
  }
  async cancel(): Promise<void> {
    this.cancelling = true;
    await this.perform(() => window.desktop.cancelBatch());
  }
  handleConversion(event: ConversionEvent): void {
    if (event.type === 'started') {
      this.total = event.total;
      this.addLog('info', `Started batch: ${event.total} files.`);
    }
    if (event.type === 'file') {
      this.statuses = { ...this.statuses, [event.fileId]: event.status };
      this.addLog(
        event.status,
        `${event.name}: ${event.message}${event.outputPath && event.status === 'success' ? `\n${event.outputPath}` : ''}`
      );
    }
    if (event.type === 'progress') {
      this.completed = event.completed;
      this.total = event.total;
    }
    if (event.type === 'finished') {
      this.running = false;
      this.cancelling = false;
      this.summary = event.summary;
      this.addLog(
        'info',
        `${event.summary.cancelled ? 'Stopped' : 'Finished'}: ${event.summary.succeeded} converted, ${event.summary.failed} failed, ${event.summary.skipped} skipped.`
      );
    }
  }
}
