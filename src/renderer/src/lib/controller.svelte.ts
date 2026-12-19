import { summarizeBatch, type BatchPreflight } from './batch-preflight';
import { readClearSuccessful, saveClearSuccessful } from './preferences/clear-successful';
import { defaultSettings } from '../../../shared/settings';
import { cacheLogPanelWidth, readLogPanelWidth } from './preferences/log-panel';
import type {
  AppInfo,
  ArchivedQueue,
  ArchivedQueueReview,
  BatchSummary,
  ColorInterpretation,
  IffAlphaAssociation,
  FileDetails,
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
  moveRetryId?: string;
  moveCandidate?: { fileId: string; sourcePath: string; outputPath: string; batch: number };
}
function logPathKey(path: string): string {
  return path.replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '').replace(/\//g, '\\').toLowerCase();
}
function matchesOriginalPublication(result: ConversionResult, review: OriginalReview): boolean {
  // A publication ID takes precedence over a legacy review ID. Catalog IDs
  // and output paths can both be reused by a later conversion.
  const publicationId = review.publicationId ?? review.id;
  const resultPublicationId = result.publicationId ?? result.original?.publicationId;
  return resultPublicationId
    ? resultPublicationId === publicationId
    : !review.publicationId && result.original?.id === review.id;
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
  // Restored rows without an authoritative terminal outcome are never retried
  // until the user removes and explicitly selects the source again.
  restoredReviewIds = $state<string[]>([]);
  sessionPendingIds = $state<string[]>([]);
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
  staged = $state(0);
  staging = $state(false);
  total = $state(0);
  summary = $state<BatchSummary | null>(null);
  originalReviews = $state<OriginalReview[]>([]);
  sessionOriginalReviews = $state<Record<string, { review: OriginalReview; canMove: boolean }>>({});
  originalReviewOpen = $state(true);
  checkingOriginalRetries = $state(false);
  originalReviewBusy = $state(false);
  archivedQueues = $state<ArchivedQueue[]>([]);
  archivedReview = $state<{ id: string; review: ArchivedQueueReview } | null>(null);
  previousResults = $state<ConversionResult[]>([]);
  recoveryEntries = $state<RecoveryEntry[]>([]);
  recycleReviews = $state<RecycleReview[]>([]);
  error = $state('');
  scanning = $state(false);
  sessionRestoring = $state(false);
  clearSuccessful = $state(readClearSuccessful());
  setClearSuccessful(value: boolean): void {
    this.clearSuccessful = value;
    saveClearSuccessful(value);
  }
  recoverableQueue = $state<{
    pending: number;
    uncertain: number;
    finished: number;
    needsReview?: number;
  } | null>(null);
  recoverySkippedIds = $state<string[]>([]);
  private recoveryLastIncludeInterrupted = false;
  private nextLog = 0;
  private originalLogBatch = 0;
  private liveFilesRef?: InputFile[];
  private liveFiles = new Map<string, InputFile>();
  private saveQueue = Promise.resolve();
  private capabilityRequest = 0;
  private originalRetryRevision = 0;
  constructor() {
    this.settings.logPanelWidth = readLogPanelWidth(this.settings.logPanelWidth);
  }
  private addLog(level: string, message: string, extra: Partial<Pick<LogEntry, 'moveRetryId' | 'moveCandidate'>> = {}): void {
    this.logs.push({ id: this.nextLog++, level, message, ...extra });
    // Trim in blocks: shifting a reactive array on every message is costly.
    if (this.logs.length > 1200) this.logs = this.logs.slice(-1000);
  }
  async perform<T>(action: () => Promise<T>): Promise<T | undefined> {
    try {
      return await action();
    } catch (error) {
      this.error = error instanceof Error ? error.message : typeof error === 'string' && error.trim() ? error : 'Operation failed.';
      console.error('[JXL] Operation failed:', error);
      return undefined;
    }
  }
  async initialize(): Promise<void> {
    console.info('[JXL] Loading application state');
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
      console.info('[JXL] Application ready');
      void this.refreshOriginalRetries();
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
    if (this.sessionRestoring || this.scanning || this.running || this.preflight) return;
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
      for (const file of saved.intake.files) this.recoveredIds.add(file.id);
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
      for (const file of saved.intake.files) this.recoveredIds.add(file.id);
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
    if (this.restoredReviewIds.includes(id)) {
      this.restoredReviewIds = this.restoredReviewIds.filter((entry) => entry !== id);
      const results = { ...this.results };
      delete results[id];
      this.results = results;
    }
  }
  clearFiles(): void {
    this.files = [];
    this.selectedId = '';
    this.sourceReviewId = '';
    this.statuses = {};
    this.restoredReviewIds = [];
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
  private readonly recoveredIds = new Set<string>();
  readonly inspected = new WeakMap<InputFile, FileDetails>();
  preflight = $state.raw<(BatchPreflight & { failedOnly: boolean; signature: string }) | null>(null);
  confirming = $state(false);
  private planBatch(failedOnly: boolean) {
    const candidates = failedOnly
      ? this.files.filter((file) => !this.restoredReviewIds.includes(file.id) && ['error', 'needs-review', 'reviewed'].includes(this.statuses[file.id]))
      : this.startableFiles;
    if (!candidates.length) return;
    const files = candidates.filter((file) => this.results[file.id]?.reviewIssue !== 'output-uncertain');
    const settings = $state.snapshot(this.settings);
    const summary = summarizeBatch(candidates, settings, {
      statuses: this.statuses,
      results: this.results,
      recovered: this.recoveredIds,
      inspected: this.inspected,
      registryState: this.info.recoveryRegistryState,
      encoderExists: this.info.encoderExists,
      capabilities: this.encoderCapabilities
    });
    const signature = JSON.stringify([settings, candidates, summary]);
    return { files, settings, preview: { ...summary, failedOnly, signature } };
  }
  async start(failedOnly = false): Promise<void> {
    if (this.sessionRestoring || this.scanning || this.running || this.originalReviewBusy || this.preflight) return;
    const preview = this.planBatch(failedOnly)?.preview;
    if (!preview) return;
    const pending = { ...preview, checkingPublication: true };
    this.preflight = pending;
    let blocked: boolean | undefined;
    try {
      blocked = await window.desktop.outputPublicationBlocked();
    } catch {
      // A failed IPC call gives no evidence about journal safety.
    }
    if (this.preflight !== pending) return;
    if (blocked !== false) {
      preview.blockers.push(blocked === true
        ? 'Check Recovery for unfinished or unverified outputs before starting or retrying any batch.'
        : 'Could not check for unresolved outputs. Cancel and try again.');
    }
    this.preflight = preview;
  }
  cancelPreflight(): void {
    this.preflight = null;
  }
  async continueBatch(): Promise<void> {
    const previous = this.preflight;
    if (!previous || previous.checkingPublication || previous.blockers.length || this.confirming) return;
    this.confirming = true;
    try {
      await this.saveQueue;
    } finally {
      this.confirming = false;
    }
    if (this.preflight !== previous || this.scanning || this.running || this.originalReviewBusy) return;
    const plan = this.planBatch(previous.failedOnly);
    if (!plan || plan.preview.signature !== previous.signature) {
      this.preflight = null;
      this.error = 'The files or settings changed. Start again to review the updated batch.';
      return;
    }
    this.preflight = null;
    const { files, settings: s } = plan;
    this.error = '';
    this.sessionOriginalReviews = {};
    this.checkingOriginalRetries = false;
    this.summary = null;
    this.completed = 0;
    this.staged = 0;
    this.staging = true;
    this.total = files.length;
    this.running = true;
    this.sessionPendingIds = files.map((file) => file.id);
    this.cancelling = false;
    this.addLog('info', `Preparing batch: checking ${files.length} files.`);
    if ((s.compareNearLossless || s.compareJpegTranscode) && files.some(file => (file.encodingOverrides?.distance ?? s.distance) > 0))
      this.addLog('info', `Eligible files are compared against the smallest output. Preferred lossless results may be up to ${s.compareLosslessThresholdPercent}% larger; JPEG transcode takes priority over pixel lossless.`);
    if (files.some((file) => /\.png$/i.test(file.path))) {
      this.addLog('warning', 'PNG text, resolution, and embedded color-profile metadata may not be preserved in the JXL. Protected-original settings apply.');
    }
    try {
      await window.desktop.startBatch({
        fileIds: files.map((file) => file.id),
        settings: s,
        ...this.reviewOptions(files)
      });
    } catch (error) {
      this.running = false;
      this.sessionPendingIds = [];
      this.error = error instanceof Error ? error.message : typeof error === 'string' && error.trim() ? error : 'Could not start conversion.';
      this.addLog('error', `Batch could not start: ${this.error}`);
      void this.refreshOriginalRetries();
    }
  }
  get startableFiles(): InputFile[] {
    const remaining = this.remainingFiles.filter((file) => !this.restoredReviewIds.includes(file.id));
    return remaining.length ? remaining : this.files.filter(
      (file) => !this.restoredReviewIds.includes(file.id) && this.results[file.id]?.reviewIssue !== 'output-uncertain'
    );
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
    try { await window.desktop.cancelBatch(); }
    catch (error) {
      this.cancelling = false;
      this.error = error instanceof Error ? error.message : typeof error === 'string' && error.trim() ? error : 'Could not stop conversion.';
    }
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
          for (const id of group) {
            if (this.sessionOriginalReviews[id]?.review.retryStorage === 'interrupted')
              delete this.sessionOriginalReviews[id];
          }
        }
      });
    } finally {
      this.originalReviewBusy = false;
    }
  }
  dismissSessionOriginalReview(id: string): void {
    delete this.sessionOriginalReviews[id];
  }
  async dismissAllOriginalReviews(includeEarlier = true): Promise<void> {
    if (this.originalReviewBusy) return;
    const interrupted = Object.values(this.sessionOriginalReviews)
      .filter(({ review }) => includeEarlier && review.retryStorage === 'interrupted')
      .map(({ review }) => review.id);
    await this.dismissOriginalReviews([...new Set([...this.originalReviews.map((entry) => entry.id), ...interrupted])]);
    for (const [id, { review }] of Object.entries(this.sessionOriginalReviews)) {
      if (review.retryStorage === 'interrupted' || (!includeEarlier && review.retryStorage === 'restored')) continue;
      delete this.sessionOriginalReviews[id];
    }
  }
  async retryOriginal(id: string): Promise<void> {
    if (this.running || this.originalReviewBusy) return;
    this.originalRetryRevision++;
    this.originalReviewBusy = true;
    this.checkingOriginalRetries = false;
    const saved = this.sessionOriginalReviews[id]?.review.retryStorage;
    try {
      await this.perform(async () => {
        const updated = await window.desktop.retryOriginal(id);
        this.originalReviews = this.originalReviews.map((entry) => entry.id === id ? updated : entry);
        if (this.sessionOriginalReviews[id]) this.sessionOriginalReviews[id] = { review: updated, canMove: false };
        this.applyOriginalLocation(updated, 'retry');
        if (updated.status === 'moved') this.addLog('info', `${updated.sourcePath}: Original moved to ${updated.destinationPath}.`);
      });
    } finally {
      this.originalRetryRevision++;
      this.originalReviewBusy = false;
      if (saved) await this.refreshOriginalRetries();
    }
  }
  get moveRetryReviews(): OriginalReview[] {
    return Object.values(this.sessionOriginalReviews).map(({ review }) => review)
      .filter((review) => review.retryAction === 'move' && review.retryStorage !== 'interrupted');
  }
  async retryAllOriginalMoves(): Promise<void> {
    if (this.running || this.originalReviewBusy || !window.desktop?.retryOriginalMoves) return;
    const selected = this.moveRetryReviews;
    if (!selected.length) return;
    this.originalRetryRevision++;
    this.originalReviewBusy = true;
    this.checkingOriginalRetries = false;
    try {
      const outcomes = await window.desktop.retryOriginalMoves(selected.map((review) => review.id));
      for (const outcome of outcomes) {
        const previous = selected.find((review) => review.id === outcome.id);
        if (outcome.review) {
          this.originalReviews = this.originalReviews.map((entry) => entry.id === outcome.id ? outcome.review! : entry);
          if (this.sessionOriginalReviews[outcome.id]) this.sessionOriginalReviews[outcome.id] = { review: outcome.review, canMove: false };
          this.applyOriginalLocation(outcome.review, 'retry');
          this.addLog('info', `${outcome.review.sourcePath}: Original moved to ${outcome.review.destinationPath}.`);
        } else {
          this.addLog('warning', `${previous?.sourcePath ?? outcome.id}: Move retry failed: ${outcome.error ?? 'Unknown error'}`, { moveRetryId: outcome.id });
        }
      }
    } catch (error) {
      this.error = error instanceof Error ? error.message : String(error);
      this.addLog('warning', `Could not retry original moves: ${this.error}`);
    } finally {
      this.originalRetryRevision++;
      this.originalReviewBusy = false;
      await this.refreshOriginalRetries();
    }
  }
  async refreshOriginalRetries(): Promise<void> {
    if (!window.desktop?.listRetryOriginals || this.originalReviewBusy || this.running) return;
    this.checkingOriginalRetries = true;
    const session = this.sessionOriginalReviews;
    const revision = ++this.originalRetryRevision;
    try {
      const entries = await window.desktop.listRetryOriginals();
      if (this.running || this.originalReviewBusy || this.sessionOriginalReviews !== session || this.originalRetryRevision !== revision) return;
      const returned = new Set(entries.map((entry) => entry.id));
      for (const { review } of Object.values(session)) {
        if (review.retryStorage && !returned.has(review.id)) delete session[review.id];
      }
      for (const entry of entries) {
        const current = entry.retryStorage !== 'restored' && entry.retryStorage !== 'interrupted';
        const previous = current ? session[entry.fileId]?.review : undefined;
        const merge = previous && !previous.retryStorage && !previous.retryAction &&
          previous.sourcePath === entry.sourcePath && previous.outputPath === entry.outputPath;
        const review = merge ? { ...entry, message: `${previous.message} ${entry.message}` } : entry;
        if (merge && entry.fileId !== entry.id) delete session[entry.fileId];
        session[entry.id] = { review, canMove: false };
        const result = this.results[entry.fileId];
        if (current && result && matchesOriginalPublication(result, review))
          this.results[entry.fileId] = { ...result, original: review };
      }
      // Bind only log entries from the current batch to one unambiguous,
      // independently authorized retry. Never infer authority from log text.
      for (const log of this.logs) {
        const candidate = log.moveCandidate;
        if (log.moveRetryId || !candidate || candidate.batch !== this.originalLogBatch) continue;
        const matches = entries.filter((entry) => entry.retryAction === 'move' && entry.fileId === candidate.fileId
          && logPathKey(entry.sourcePath) === logPathKey(candidate.sourcePath)
          && logPathKey(entry.outputPath) === logPathKey(candidate.outputPath));
        if (matches.length === 1) log.moveRetryId = matches[0].id;
      }
      if (entries.length) this.originalReviewOpen = true;
    } catch (error) {
      this.addLog('warning', `Could not load original action retries: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      if (this.originalRetryRevision === revision) this.checkingOriginalRetries = false;
    }
  }
  async reviewOriginal(
    id: string,
    action: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<void> {
    if (this.running || this.originalReviewBusy) return;
    this.originalRetryRevision++;
    this.originalReviewBusy = true;
    try {
      await this.perform(async () => {
        const updated = await window.desktop.reviewOriginal(id, action);
        if (this.sessionOriginalReviews[id]) {
          this.sessionOriginalReviews[id] = { review: updated, canMove: false };
          const result = this.results[updated.fileId];
          if (result) this.results[updated.fileId] = { ...result, original: updated };
        } else {
          this.originalReviews = this.originalReviews.map((entry) =>
            entry.id === id ? updated : entry
          );
          this.applyOriginalLocation(updated);
        }
      });
    } finally {
      this.originalRetryRevision++;
      this.originalReviewBusy = false;
      await this.refreshOriginalRetries();
    }
  }
  private applyOriginalLocation(review: OriginalReview, mode: 'review' | 'retry' = 'review'): void {
    // Journal/manual review IDs describe original-file actions, while retries
    // must target the exact publication even when a catalog ID has been reused.
    const updated = (result: ConversionResult, fileId?: string): ConversionResult =>
      (mode === 'retry' ? matchesOriginalPublication(result, review)
        : fileId === review.fileId || result.original?.id === review.id)
        ? { ...result, original: review } : result;
    this.previousResults = this.previousResults.map((result) => updated(result));
    this.archivedQueues = this.archivedQueues.map((archive) => ({
      ...archive,
      results: archive.results?.map((result) => updated(result))
    }));
    this.results = Object.fromEntries(
      Object.entries(this.results).map(([id, result]) => [id, updated(result, id)])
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
      this.inspected.delete(file);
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
    if (event.type === 'preparing') {
      this.addLog('info', event.completed === 0
        ? `Checking source files and planning output paths (${event.total} files).`
        : `Checked ${event.completed} of ${event.total} source files.`);
    }
    if (event.type === 'started') {
      this.originalLogBatch++;
      this.total = event.total;
      this.addLog('info', `Started batch: ${event.total} files.`);
    }
    if (event.type === 'warning') this.addLog('warning', `${event.name}: ${event.message}`);
    if (event.type === 'file') {
      if (event.status !== 'running') {
        this.restoredReviewIds = this.restoredReviewIds.filter((id) => id !== event.fileId);
        this.sessionPendingIds = this.sessionPendingIds.filter((id) => id !== event.fileId);
      }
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
        `${event.name}: ${event.message}${event.sourcePath ? `\nSource: ${event.sourcePath}` : ''}${event.outputPath ? `\nOutput: ${event.outputPath}` : ''}`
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
    if (event.type === 'original-action-result') {
      const result = this.results[event.fileId];
      this.addLog(event.status === 'blocked' ? 'warning' : 'info', `${result?.name ?? event.sourcePath}: ${event.message}`,
        event.status === 'blocked' && result?.outputPath ? { moveCandidate: { fileId: event.fileId, sourcePath: event.sourcePath, outputPath: result.outputPath, batch: this.originalLogBatch } } : {});
      if (result?.status !== 'success' || !result.outputPath) return;
      const review: OriginalReview = {
        id: event.fileId,
        fileId: event.fileId,
        sourcePath: event.sourcePath,
        outputPath: result.outputPath,
        destinationPath: event.destinationPath,
        stagingPath: event.stagingPath,
        status: event.status,
        message: event.message,
        reasons: []
      };
      this.results[event.fileId] = { ...result, original: review };
      this.sessionOriginalReviews[event.fileId] = { review, canMove: event.canMove };
      this.originalReviewOpen = true;
    }
    if (event.type === 'progress') {
      this.completed = event.completed;
      this.total = event.total;
    }
    if (event.type === 'staging') {
      this.staged = event.completed;
      this.total = event.total;
      this.staging = event.completed < event.total;
    }
    if (event.type === 'pause-state') this.paused = event.paused;
    if (event.type === 'session-interrupted') {
      this.running = false;
      this.staging = false;
      this.cancelling = false;
      this.paused = false;
      this.holdUnverifiedSessionFiles();
      void this.refreshOriginalRetries();
      this.error = 'The previous conversion stopped unexpectedly. Review recovery information before retrying unresolved files.';
    }
    if (event.type === 'finished') {
      this.holdUnverifiedSessionFiles();
      this.running = false;
      this.staging = false;
      this.cancelling = false;
      this.paused = false;
      this.summary = event.summary;
      void this.refreshOriginalRetries();
      if (this.restoredReviewIds.length && !this.error)
        this.error = 'Some reloaded files have no verified outcome. Review recovery information, then remove and re-add them if appropriate.';
      if (this.clearSuccessful) {
        this.files = this.files.filter((file) => this.statuses[file.id] !== 'success');
        if (!this.files.some((file) => file.id === this.selectedId)) this.selectedId = '';
      }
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
  private holdUnverifiedSessionFiles(): void {
    if (!this.sessionPendingIds.length) return;
    const pending = new Set(this.sessionPendingIds);
    this.restoredReviewIds = [...new Set([...this.restoredReviewIds, ...pending])];
    for (const file of this.files) {
      if (!pending.has(file.id)) continue;
      this.statuses[file.id] = 'needs-review';
      this.results[file.id] = { name: file.name, status: 'needs-review', message: 'No verified conversion outcome was received. Review recovery information, then remove and re-add this file if appropriate.' };
    }
    this.sessionPendingIds = [];
  }
}

