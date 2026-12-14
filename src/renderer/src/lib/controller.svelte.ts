import { defaultSettings } from '../../../shared/settings';
import { cacheLogPanelWidth, readLogPanelWidth } from './preferences/log-panel';
import type {
  AppInfo,
  ArchivedQueue,
  ArchivedQueueReview,
  BatchSummary,
  ColorInterpretation,
  IffAlphaAssociation,
  FileEncodingSettings,
  ExrChannelSelection,
  SourceIdentity,
  ConversionEvent,
  ConversionResult,
  EncoderCapabilityInfo,
  InputFile,
  OriginalReview,
  RecoveryEntry,
  RecycleReview,
  IntakeResult,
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
  results = $state<Record<string, ConversionResult>>({});
  selectedId = $state('');
  sourceReviewId = $state('');
  logs = $state<LogEntry[]>([]);
  ready = $state(false);
  encoderCapabilities = $state<EncoderCapabilityInfo | null>(null);
  checkingEncoderCapabilities = $state(false);
  encoderCapabilityError = $state('');
  running = $state(false);
  cancelling = $state(false);
  paused = $state(false);
  completed = $state(0);
  total = $state(0);
  summary = $state<BatchSummary | null>(null);
  originalReviews = $state<OriginalReview[]>([]);
  originalReviewOpen = $state(true);
  originalReviewBusy = $state(false);
  archivedQueues = $state<ArchivedQueue[]>([]);
  archivedReview = $state<{ id: string; review: ArchivedQueueReview } | null>(null);
  previousResults = $state<ConversionResult[]>([]);
  recoveryEntries = $state<RecoveryEntry[]>([]);
  recycleReviews = $state<RecycleReview[]>([]);
  error = $state('');
  scanning = $state(false);
  recoverableQueue = $state<{
    pending: number;
    uncertain: number;
    finished: number;
    needsReview?: number;
  } | null>(null);
  recoverySkippedIds = $state<string[]>([]);
  private recoveryLastIncludeInterrupted = false;
  private nextLog = 0;
  private liveFilesRef?: InputFile[];
  private liveFiles = new Map<string, InputFile>();
  private saveQueue = Promise.resolve();
  private capabilityRequest = 0;
  constructor() {
    this.settings.logPanelWidth = readLogPanelWidth(this.settings.logPanelWidth);
  }
  private addLog(level: string, message: string): void {
    this.logs.push({ id: this.nextLog++, level, message });
    // Trim in blocks: shifting a reactive array on every message is costly.
    if (this.logs.length > 1200) this.logs = this.logs.slice(-1000);
  }
  async perform<T>(action: () => Promise<T>): Promise<T | undefined> {
    try {
      return await action();
    } catch (error) {
      this.error = error instanceof Error ? error.message : typeof error === 'string' && error.trim() ? error : 'Operation failed.';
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
      this.originalReviews = initial.originalReviews ?? [];
      this.archivedQueues = initial.archivedQueues ?? [];
      this.previousResults = initial.previousResults ?? [];
      this.recoveryEntries = initial.recoveryEntries ?? [];
      this.recycleReviews = initial.recycleReviews ?? [];
      this.applyOriginalLocations(this.originalReviews);
      this.recoverableQueue = initial.recoverableQueue ?? null;
      this.error = initial.info.warning ?? '';
      this.ready = true;
      void this.refreshEncoderCapabilities();
    });
  }
  /** Read-only bootstrap while conversion and original-file actions remain disabled. */
  async initializeReadOnly(): Promise<void> {
    try {
      const initial = await window.desktop.bootstrap();
      if (!initial.info || !initial.settings || !initial.window) throw new Error('Invalid recovery information.');
      this.info = initial.info;
      this.settings = initial.settings;
      this.recoveryEntries = initial.recoveryEntries ?? [];
      this.recycleReviews = initial.recycleReviews ?? [];
      this.recoverableQueue = initial.recoverableQueue ?? null;
      this.originalReviews = initial.originalReviews ?? [];
      this.previousResults = initial.previousResults ?? [];
      this.archivedQueues = initial.archivedQueues ?? [];
      this.error = '';
      this.ready = true;
    } catch (error) {
      this.ready = false;
      this.error = error instanceof Error ? error.message : typeof error === 'string' ? error : 'Unable to load recovery information.';
    }
  }
  updateSettings(settings: Settings): void {
    const previousEncoder = this.settings.cjxlPath;
    cacheLogPanelWidth(settings.logPanelWidth);
    this.settings = settings;
    this.saveQueue = this.saveQueue.then(async () => {
      await this.perform(() => window.desktop.saveSettings(settings));
    });
    if (settings.cjxlPath !== previousEncoder) void this.refreshEncoderCapabilities();
  }
  async waitForSettingsSave(): Promise<void> {
    await this.saveQueue;
  }
  async refreshEncoderCapabilities(): Promise<void> {
    const request = ++this.capabilityRequest;
    const path = this.settings.cjxlPath;
    this.encoderCapabilities = null;
    this.encoderCapabilityError = '';
    this.checkingEncoderCapabilities = true;
    try {
      await this.saveQueue;
      const capabilities = await window.desktop.getEncoderCapabilities();
      if (request === this.capabilityRequest) {
        if (capabilities.encoderPath === path) this.encoderCapabilities = capabilities;
        else
          this.encoderCapabilityError =
            'The encoder capability result does not match the configured path. Select the encoder again.';
      }
    } catch (error) {
      if (request === this.capabilityRequest)
        this.encoderCapabilityError =
          error instanceof Error ? error.message : typeof error === 'string' && error.trim() ? error : 'Encoder capability check failed.';
    } finally {
      if (request === this.capabilityRequest) this.checkingEncoderCapabilities = false;
    }
  }
  setZoom(percent: number): void {
    this.updateSettings({ ...this.settings, zoomPercent: Math.max(50, Math.min(200, percent)) });
  }
  stepZoom(direction: number): void {
    const steps = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];
    const next =
      direction > 0
        ? steps.find((n) => n > this.settings.zoomPercent)
        : [...steps].reverse().find((n) => n < this.settings.zoomPercent);
    if (next !== undefined) this.setZoom(next);
  }
  private async intake(action: () => Promise<IntakeResult>): Promise<void> {
    this.scanning = true;
    try {
      await this.perform(async () => {
        const result = await action();
        this.mergeFiles(result.files, result.cancelled);
        if (result.errors.length) {
          for (const error of result.errors)
            this.addLog('error', `${error.path}: ${error.message}`);
          this.error = `${result.errors.length} input(s) could not be read. See the log for details.`;
        }
      });
    } finally {
      this.scanning = false;
    }
  }
  async addFiles(): Promise<void> {
    await this.intake(() => window.desktop.selectFiles());
  }
  async addFolder(): Promise<void> {
    await this.intake(() => window.desktop.selectFolder());
  }
  async cancelIntake(): Promise<void> {
    await this.perform(() => window.desktop.cancelIntake());
  }
  async savePendingQueue(): Promise<void> {
    const remaining = this.remainingFiles;
    await this.perform(() =>
      window.desktop.saveQueue({
        fileIds: remaining.map((file) => file.id),
        settings: $state.snapshot(this.settings),
        ...this.reviewOptions(remaining)
      })
    );
  }
  async loadQueue(): Promise<void> {
    await this.perform(async () => {
      const saved = await window.desktop.loadQueue();
      if (!saved) return;
      this.files = saved.intake.files;
      this.statuses = {};
      this.results = {};
      this.updateSettings(saved.settings);
      if (saved.intake.errors.length) {
        for (const error of saved.intake.errors)
          this.addLog('error', `${error.path}: ${error.message}`);
        this.error = `${saved.intake.errors.length} saved inputs could not be loaded. See the log for details.`;
      }
    });
  }
  async recoverQueue(includeInterrupted = false): Promise<void> {
    this.recoveryLastIncludeInterrupted = includeInterrupted;
    await this.perform(async () => {
      const excluded = [...new Set([...this.recoverySkippedIds, ...this.files.map((file) => file.id)])].slice(0, 10_000);
      const saved = await window.desktop.recoverQueue(includeInterrupted, excluded);
      if (!saved) return;
      const existingIds = new Set(this.files.map((file) => file.id));
      this.files = [...this.files, ...saved.intake.files.filter((file) => !existingIds.has(file.id))];
      for (const item of saved.needsReview ?? []) {
        if (existingIds.has(item.fileId)) continue;
        const file = this.files.find((entry) => entry.id === item.fileId);
        if (!file) continue;
        this.statuses = { ...this.statuses, [item.fileId]: 'needs-review' };
        this.results = {
          ...this.results,
          [item.fileId]: {
            name: file.name,
            status: 'needs-review',
            message: item.message,
            reviewIssue: item.reviewIssue
          }
        };
      }
      if (saved.intake.errors.length) {
        this.recoverySkippedIds = [...new Set([...this.recoverySkippedIds, ...saved.intake.errors.filter((error) => error.fileId && !error.deferred).map((error) => error.fileId!)])];
        for (const error of saved.intake.errors)
          this.addLog('error', `${error.path}: ${error.message}`);
        this.error = `${saved.intake.errors.length} saved inputs could not be safely recovered. See the log for details.`;
      }
    });
  }
  async initializeRecoveryRegistry(): Promise<void> {
    await this.perform(async () => {
      await window.desktop.initializeRecoveryRegistry('acknowledge-unknown-history');
      this.info = (await window.desktop.bootstrap()).info;
    });
  }
  async retryRecoveryFailures(): Promise<void> {
    this.recoverySkippedIds = [];
    await this.recoverQueue(this.recoveryLastIncludeInterrupted);
  }
  async reviewArchivedQueue(id: string): Promise<void> {
    await this.perform(async () => {
      if (!window.desktop.reviewArchivedQueue) throw new Error('Archive review is unavailable.');
      this.archivedReview = null;
      this.archivedReview = { id, review: await window.desktop.reviewArchivedQueue(id) };
    });
  }
  async recoverArchivedQueue(includeInterrupted = false): Promise<void> {
    const selected = this.archivedReview;
    if (!selected || !this.info.recoveryAvailable) return;
    this.archivedReview = null;
    await this.perform(async () => {
      if (!window.desktop.recoverArchivedQueue) throw new Error('Archive recovery is unavailable.');
      const saved = await window.desktop.recoverArchivedQueue(selected.review.token, includeInterrupted, this.files.map((file) => file.id));
      const existing = new Set(this.files.map((file) => file.id));
      this.files = [...this.files, ...saved.intake.files.filter((file) => !existing.has(file.id))];
      for (const item of saved.needsReview ?? []) {
        const file = this.files.find((entry) => entry.id === item.fileId);
        if (!file || existing.has(item.fileId)) continue;
        this.statuses = { ...this.statuses, [item.fileId]: 'needs-review' };
        this.results = { ...this.results, [item.fileId]: { name: file.name, status: 'needs-review', message: item.message, reviewIssue: item.reviewIssue } };
      }
      if (saved.intake.errors.length) {
        for (const error of saved.intake.errors) this.addLog('error', `${error.path}: ${error.message}`);
        this.error = `${saved.intake.errors.length} saved inputs could not be safely recovered. See the log for details.`;
      }
    });
  }
  async archiveQueue(): Promise<void> {
    await this.perform(async () => {
      const path = await window.desktop.archiveQueue();
      this.recoverableQueue = null;
      this.recoverySkippedIds = [];
      this.recoveryEntries = [];
      if (path) {
        this.addLog('info', `Previous batch record archived for review: ${path}`);
        this.archivedQueues = (await window.desktop.bootstrap()).archivedQueues ?? [];
        this.previousResults = [];
      }
    });
  }
  async clearPreviousResults(): Promise<void> {
    await this.perform(async () => {
      await window.desktop.clearPreviousResults();
      this.previousResults = [];
    });
  }
  async clearArchivedQueues(): Promise<void> {
    await this.perform(async () => {
      await window.desktop.clearArchivedQueues();
      this.archivedQueues = [];
    });
  }
  async dropPaths(paths: string[]): Promise<void> {
    await this.intake(() => window.desktop.addDroppedPaths(paths));
  }
  async dropFiles(files: File[]): Promise<void> {
    await this.intake(() => window.desktop.addDroppedFiles(files));
  }
  private mergeFiles(files: InputFile[], cancelled = false): void {
    this.files = [...new Map([...this.files, ...files].map((file) => [file.id, file])).values()];
    if (!files.length && !cancelled) this.error = 'No supported images were added.';
  }
  removeSelected(): void {
    this.removeFile(this.selectedId);
  }
  removeFile(id: string): void {
    if (this.running) return;
    this.files = this.files.filter((file) => file.id !== id);
    if (this.selectedId === id) this.selectedId = '';
    if (this.sourceReviewId === id) this.sourceReviewId = '';
    const statuses = { ...this.statuses };
    delete statuses[id];
    this.statuses = statuses;
  }
  clearFiles(): void {
    this.files = [];
    this.selectedId = '';
    this.sourceReviewId = '';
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
  async authorizeTypedOutput(): Promise<void> {
    const path = this.settings.outputDir;
    if (!path.trim()) { this.error = 'Enter an output folder first.'; return; }
    await this.perform(async () => {
      const selected = await window.desktop.authorizeOutputDirectory(path);
      if (selected && this.settings.outputDir === path) this.updateSettings({ ...this.settings, outputDir: selected });
    });
  }
  async setOutputToSelected(): Promise<void> {
    const file = this.files.find((file) => file.id === this.selectedId);
    if (!file) { this.error = 'Select an input file first.'; return; }
    await this.perform(async () => {
      const directory = await window.desktop.authorizeSelectedInputDirectory(file.id);
      if (directory && this.selectedId === file.id) this.updateSettings({ ...this.settings, outputDir: directory });
    });
  }
  async resetSettings(): Promise<void> {
    if (!window.confirm('Reset all settings to their defaults?')) return;
    await this.saveQueue;
    await this.perform(async () => {
      this.settings = await window.desktop.resetSettings();
      cacheLogPanelWidth(this.settings.logPanelWidth);
      this.info = (await window.desktop.bootstrap()).info;
      void this.refreshEncoderCapabilities();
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
        void this.refreshEncoderCapabilities();
      }
    });
  }
  async start(failedOnly = false): Promise<void> {
    const candidates = failedOnly
      ? this.files.filter((file) =>
          ['error', 'needs-review', 'reviewed'].includes(this.statuses[file.id])
        )
      : this.remainingFiles;
    const files = candidates.filter((file) => this.results[file.id]?.reviewIssue !== 'output-uncertain');
    if (this.running) return;
    if (!files.length) {
      if (candidates.length) this.error = 'Inspect uncertain outputs and their retained journal before retrying.';
      return;
    }
    this.error = '';
    this.summary = null;
    this.completed = 0;
    this.total = files.length;
    this.running = true;
    this.cancelling = false;
    try {
      await this.saveQueue;
      await window.desktop.startBatch({
        fileIds: files.map((file) => file.id),
        settings: $state.snapshot(this.settings),
        ...this.reviewOptions(files)
      });
    } catch (error) {
      this.running = false;
      this.error = error instanceof Error ? error.message : 'Could not start conversion.';
    }
  }
  get remainingFiles(): InputFile[] {
    return this.files.filter(
      (file) => !['success', 'skipped'].includes(this.statuses[file.id] ?? '')
    );
  }
  private colorChoicesFor(files: InputFile[]): Record<string, ColorInterpretation | null> {
    return Object.fromEntries(
      files
        .filter((file) => /\.(?:iff|exr)$/i.test(file.path))
        .map((file) => [file.id, file.colorInterpretation ?? null])
    );
  }
  private encodingOverridesFor(files: InputFile[]): Record<string, FileEncodingSettings | null> {
    return Object.fromEntries(
      files
        .filter((file) => /\.(?:iff|exr)$/i.test(file.path))
        .map((file) => [
          file.id,
          file.encodingOverrides ? $state.snapshot(file.encodingOverrides) : null
        ])
    );
  }
  private reviewedIdentitiesFor(files: InputFile[]): Record<string, SourceIdentity | null> {
    return Object.fromEntries(
      files
        .filter((file) => /\.(?:iff|exr)$/i.test(file.path))
        .map((file) => [
          file.id,
          file.reviewedSourceIdentity ? $state.snapshot(file.reviewedSourceIdentity) : null
        ])
    );
  }
  private exrSelectionsFor(files: InputFile[]): Record<string, ExrChannelSelection | null> {
    return Object.fromEntries(
      files
        .filter((file) => /\.exr$/i.test(file.path))
        .map((file) => [file.id, file.exrSelection ? $state.snapshot(file.exrSelection) : null])
    );
  }
  private reviewOptions(files: InputFile[]) {
    if (!files.some((file) => /\.(?:iff|exr)$/i.test(file.path))) return {};
    return {
      colorInterpretations: this.colorChoicesFor(files),
      encodingOverrides: this.encodingOverridesFor(files),
      reviewedSourceIdentities: this.reviewedIdentitiesFor(files),
      exrSelections: this.exrSelectionsFor(files),
      ...(files.some((file) => file.iffAlpha !== undefined)
        ? {
            iffAlphaAssociations: Object.fromEntries(
              files.filter((file) => /\.iff$/i.test(file.path)).map((file) => [file.id, file.iffAlpha ?? null])
            )
          }
        : {})
    };
  }
  openSourceReview(id: string): void {
    const file = this.files.find((entry) => entry.id === id);
    if (file && this.results[id]?.reviewIssue !== 'output-uncertain' && /\.(?:iff|exr)$/i.test(file.path)) this.sourceReviewId = id;
  }
  applySourceReview(
    id: string,
    choice: ColorInterpretation,
    overrides: FileEncodingSettings,
    identity: SourceIdentity,
    exrSelection?: ExrChannelSelection,
    iffAlpha?: IffAlphaAssociation
  ): void {
    this.files = this.files.map((file) =>
      file.id === id
        ? {
            ...file,
            colorInterpretation: choice,
            encodingOverrides: { ...overrides },
            reviewedSourceIdentity: identity,
            exrSelection,
            iffAlpha
          }
        : file
    );
    if (['error', 'needs-review'].includes(this.statuses[id]))
      this.statuses = { ...this.statuses, [id]: 'reviewed' };
  }
  clearSourceReview(id: string): void {
    this.files = this.files.map((file) =>
      file.id === id
        ? {
            ...file,
            colorInterpretation: undefined,
            encodingOverrides: undefined,
            reviewedSourceIdentity: undefined,
            exrSelection: undefined,
            iffAlpha: undefined
          }
        : file
    );
    if (this.statuses[id] === 'reviewed')
      this.statuses = { ...this.statuses, [id]: 'needs-review' };
  }
  async cancel(): Promise<void> {
    this.cancelling = true;
    await this.perform(() => window.desktop.cancelBatch());
  }
  async togglePause(): Promise<void> {
    await this.perform(() => window.desktop.setBatchPaused(!this.paused));
  }
  async dismissOriginalReviews(ids: string[]): Promise<void> {
    if (!ids.length || this.originalReviewBusy) return;
    this.originalReviewBusy = true;
    try {
      await this.perform(async () => {
        for (let offset = 0; offset < ids.length; offset += 500) {
          const group = ids.slice(offset, offset + 500);
          await window.desktop.dismissOriginalReviews(group);
          const dismissed = new Set(group);
          this.originalReviews = this.originalReviews.filter((entry) => !dismissed.has(entry.id));
        }
      });
    } finally {
      this.originalReviewBusy = false;
    }
  }
  async retryOriginal(id: string): Promise<void> {
    await this.perform(async () => {
      const updated = await window.desktop.retryOriginal(id);
      this.originalReviews = this.originalReviews.map((entry) =>
        entry.id === id ? updated : entry
      );
      this.applyOriginalLocation(updated);
    });
  }
  async reviewOriginal(
    id: string,
    action: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<void> {
    await this.perform(async () => {
      const updated = await window.desktop.reviewOriginal(id, action);
      this.originalReviews = this.originalReviews.map((entry) =>
        entry.id === id ? updated : entry
      );
      this.applyOriginalLocation(updated);
    });
  }
  private applyOriginalLocation(review: OriginalReview): void {
    const updated = (result: ConversionResult): ConversionResult =>
      result.original?.id === review.id ? { ...result, original: review } : result;
    this.previousResults = this.previousResults.map(updated);
    this.archivedQueues = this.archivedQueues.map((archive) => ({
      ...archive,
      results: archive.results?.map(updated)
    }));
    this.results = Object.fromEntries(
      Object.entries(this.results).map(([id, result]) => [
        id,
        id === review.fileId || result.original?.id === review.id
          ? { ...result, original: review }
          : result
      ])
    );
    const matches = (file: InputFile): boolean =>
      file.id === review.fileId || file.path.toLowerCase() === review.sourcePath.toLowerCase();
    const relocated =
      review.stagingPath ?? (review.status === 'moved' ? review.destinationPath : undefined);
    if (relocated) {
      const path = relocated;
      const name = path.split(/[\\/]/).at(-1) ?? path;
      this.files = this.files.map((file) =>
        matches(file) ? { ...file, path, name, directory: path.slice(0, -(name.length + 1)) } : file
      );
    }
    if (
      review.status === 'recycled' ||
      review.status === 'deleted' ||
      review.status === 'archived'
    ) {
      if (this.files.some((file) => file.id === this.selectedId && matches(file)))
        this.selectedId = '';
      this.files = this.files.filter((file) => !matches(file));
    }
  }
  /** Apply recovered journal entries in one pass instead of rescanning the queue per entry. */
  private applyOriginalLocations(reviews: OriginalReview[]): void {
    if (!reviews.length) return;
    type Indexed = { review: OriginalReview; index: number };
    const byId = new Map<string, Indexed[]>();
    const byPath = new Map<string, Indexed[]>();
    const byReview = new Map<string, Indexed>();
    reviews.forEach((review, index) => {
      const entry = { review, index };
      byId.set(review.fileId, [...(byId.get(review.fileId) ?? []), entry]);
      const path = review.sourcePath.toLowerCase();
      byPath.set(path, [...(byPath.get(path) ?? []), entry]);
      byReview.set(review.id, entry);
    });
    const updateResult = (result: ConversionResult, fileId?: string): ConversionResult => {
      const ids = fileId ? byId.get(fileId) : undefined;
      const byFile = ids?.at(-1);
      const byOriginal = result.original ? byReview.get(result.original.id) : undefined;
      const latest = !byFile
        ? byOriginal
        : !byOriginal || byFile.index > byOriginal.index
          ? byFile
          : byOriginal;
      return latest ? { ...result, original: latest.review } : result;
    };
    this.previousResults = this.previousResults.map((result) => updateResult(result));
    this.archivedQueues = this.archivedQueues.map((archive) => ({
      ...archive,
      results: archive.results?.map((result) => updateResult(result))
    }));
    this.results = Object.fromEntries(
      Object.entries(this.results).map(([id, result]) => [id, updateResult(result, id)])
    );
    const files: InputFile[] = [];
    for (const original of this.files) {
      let file = original;
      let previous = -1;
      let removed = false;
      while (true) {
        const id = byId.get(file.id)?.find((entry) => entry.index > previous);
        const path = byPath.get(file.path.toLowerCase())?.find((entry) => entry.index > previous);
        const next = !id ? path : !path || id.index <= path.index ? id : path;
        if (!next) break;
        previous = next.index;
        const review = next.review;
        const relocated =
          review.stagingPath ?? (review.status === 'moved' ? review.destinationPath : undefined);
        if (relocated) {
          const name = relocated.split(/[\\/]/).at(-1) ?? relocated;
          file = {
            ...file,
            path: relocated,
            name,
            directory: relocated.slice(0, -(name.length + 1))
          };
        }
        if (['recycled', 'deleted', 'archived'].includes(review.status)) {
          removed = true;
          break;
        }
      }
      if (removed) {
        if (this.selectedId === file.id) this.selectedId = '';
      } else files.push(file);
    }
    this.files = files;
  }
  /** Live events already contain their own result; update only their queue entry. */
  private applyLiveOriginalLocation(review: OriginalReview): void {
    if (this.liveFilesRef !== this.files) {
      this.liveFilesRef = this.files;
      this.liveFiles = new Map(this.files.map((file) => [file.id, file]));
    }
    const file = this.liveFiles.get(review.fileId);
    if (!file) return;
    const relocated =
      review.stagingPath ?? (review.status === 'moved' ? review.destinationPath : undefined);
    if (relocated) {
      const name = relocated.split(/[\\/]/).at(-1) ?? relocated;
      file.path = relocated;
      file.name = name;
      file.directory = relocated.slice(0, -(name.length + 1));
    }
    if (
      review.status === 'recycled' ||
      review.status === 'deleted' ||
      review.status === 'archived'
    ) {
      if (this.selectedId === file.id) this.selectedId = '';
      const index = this.files.findIndex((entry) => entry.id === file.id);
      if (index >= 0) this.files.splice(index, 1);
      this.liveFiles.delete(file.id);
    }
  }
  async exportResults(saved?: ConversionResult[]): Promise<void> {
    const entries = saved ? $state.snapshot(saved) : Object.values($state.snapshot(this.results));
    await this.perform(() => window.desktop.exportResults(entries));
  }
  handleConversion(event: ConversionEvent): void {
    if (event.type === 'original-moved' || event.type === 'original-invalidated') {
      const file = this.files.find((entry) => entry.id === event.fileId);
      if (!file) return;
      const normal = (path: string): string => path.replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '').replace(/\//g, '\\').toLowerCase();
      if (event.type === 'original-invalidated' || normal(file.path) !== normal(event.oldPath)) {
        this.files = this.files.filter((entry) => entry.id !== event.fileId);
        if (this.selectedId === event.fileId) this.selectedId = '';
        if (this.sourceReviewId === event.fileId) this.sourceReviewId = '';
        const statuses = { ...this.statuses };
        delete statuses[event.fileId];
        this.statuses = statuses;
        this.liveFiles.delete(event.fileId);
        return;
      }
      const name = event.newPath.split(/[\\/]/).at(-1) ?? event.newPath;
      file.path = event.newPath;
      file.name = name;
      file.directory = event.newPath.slice(0, -(name.length + 1));
      file.relativeDirectory = '';
      delete file.sourceTimes;
      delete file.reviewedSourceIdentity;
      delete file.colorInterpretation;
      delete file.exrSelection;
      return;
    }
    if (event.type === 'started') {
      this.total = event.total;
      this.addLog('info', `Started batch: ${event.total} files.`);
    }
    if (event.type === 'warning') this.addLog('warning', `${event.name}: ${event.message}`);
    if (event.type === 'file') {
      this.statuses[event.fileId] = event.status;
      if (event.fileId && event.status !== 'running')
        this.results[event.fileId] = {
          name: event.name,
          status: event.status,
          message: event.message,
          outputPath: event.outputPath,
          inputBytes: event.inputBytes,
          outputBytes: event.outputBytes,
          original: event.original,
          reviewIssue: event.reviewIssue
        };
      this.addLog(
        event.status,
        `${event.name}: ${event.message}${event.outputPath && (event.status === 'success' || event.reviewIssue === 'output-uncertain') ? `\n${event.outputPath}` : ''}`
      );
      if (event.original) {
        this.addLog(
          event.original.status === 'blocked' || event.original.status === 'failed'
            ? 'error'
            : 'info',
          `${event.name}: ${event.original.message}`
        );
        this.applyLiveOriginalLocation(event.original);
      }
    }
    if (event.type === 'original-review') {
      this.originalReviewOpen = true;
      this.originalReviews = [
        ...new Map(
          [...this.originalReviews, ...event.entries].map((entry) => [entry.id, entry])
        ).values()
      ];
    }
    if (event.type === 'progress') {
      this.completed = event.completed;
      this.total = event.total;
    }
    if (event.type === 'pause-state') this.paused = event.paused;
    if (event.type === 'finished') {
      this.running = false;
      this.cancelling = false;
      this.paused = false;
      this.summary = event.summary;
      void window.desktop
        .bootstrap()
        .then((initial) => {
          this.recoverableQueue = initial.recoverableQueue ?? null;
          this.archivedQueues = initial.archivedQueues ?? [];
          this.previousResults = initial.previousResults ?? [];
          this.recoveryEntries = initial.recoveryEntries ?? [];
          this.recycleReviews = initial.recycleReviews ?? [];
          this.applyOriginalLocations(initial.originalReviews ?? []);
        })
        .catch(() => {});
      this.addLog(
        'info',
        `${event.summary.cancelled ? 'Stopped' : 'Finished'}: ${event.summary.succeeded} converted, ${event.summary.failed} failed, ${event.summary.skipped} skipped${event.summary.needsReview ? `, ${event.summary.needsReview} need review` : ''}.`
      );
    }
  }
}

