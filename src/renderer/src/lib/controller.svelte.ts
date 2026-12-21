import { summarizeBatch, type BatchPreflight } from './batch-preflight';
import { readClearSuccessful, saveClearSuccessful } from './preferences/clear-successful';
import { defaultSettings } from '../../../shared/settings';
import { cachePanelSizes, readPanelSizes } from './preferences/panel-sizes';
import type {
  ActiveConversionJob,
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
  SavedLaterEntry,
  IntakeResult,
  Settings
} from '../../../shared/types';

export interface LogEntry {
  id: number;
  level: string;
  message: string;
  fileResultId?: string;
  moveRetryId?: string;
  moveCandidate?: { fileId: string; sourcePath: string; outputPath: string; batch: number };
  batchId?: number;
  batchTotal?: number;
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
  clearedLogResults = $state.raw<Record<string, ConversionResult>>({});
  // Restored rows without an authoritative terminal outcome are never retried
  // until the user removes and explicitly selects the source again.
  restoredReviewIds = $state<string[]>([]);
  sessionPendingIds = $state<string[]>([]);
  sessionBatchIds = $state<string[]>([]);
  sessionBatchId = $state<number | null>(null);
  private sessionSuccessfulIds = new Set<string>();
  private batchTotals = new Map<number, number>();
  sessionSaveSuccessful = false;
  selectedId = $state('');
  selectedIds = $state<string[]>([]);
  private selectionAnchor = '';
  get selectedFileIds(): string[] {
    const selected = new Set(this.selectedIds.length ? this.selectedIds : this.selectedId ? [this.selectedId] : []);
    return this.files.filter((file) => selected.has(file.id)).map((file) => file.id);
  }
  selectFile(id: string, event?: Pick<MouseEvent, 'ctrlKey' | 'metaKey' | 'shiftKey'>): void {
    if (!event?.shiftKey && !event?.ctrlKey && !event?.metaKey) {
      this.selectedIds = [id];
      this.selectedId = id;
      this.selectionAnchor = id;
      return;
    }
    const ids = this.files.map((file) => file.id);
    const index = ids.indexOf(id);
    if (index < 0) return;
    if (event?.shiftKey && ids.includes(this.selectionAnchor)) {
      const anchor = ids.indexOf(this.selectionAnchor);
      const range = ids.slice(Math.min(anchor, index), Math.max(anchor, index) + 1);
      this.selectedIds = event.ctrlKey || event.metaKey ? [...new Set([...this.selectedFileIds, ...range])] : range;
    } else if (event?.ctrlKey || event?.metaKey) {
      const selected = new Set(this.selectedFileIds);
      if (selected.has(id)) selected.delete(id); else selected.add(id);
      this.selectedIds = ids.filter((entry) => selected.has(entry));
      this.selectionAnchor = id;
    } else {
      this.selectedIds = [id];
      this.selectionAnchor = id;
    }
    this.selectedId = this.selectedIds.includes(id) ? id : this.selectedIds.at(-1) ?? '';
  }
  selectAllFiles(): void {
    this.selectedIds = this.files.map((file) => file.id);
    this.selectedId = this.selectedIds[0] ?? '';
    this.selectionAnchor = this.selectedId;
  }
  invertFileSelection(): void {
    const selected = new Set(this.selectedFileIds);
    this.selectedIds = this.files.filter((file) => !selected.has(file.id)).map((file) => file.id);
    this.selectedId = this.selectedIds[0] ?? '';
    this.selectionAnchor = this.selectedId;
  }
  deselectFiles(): void { this.selectedIds = []; this.selectedId = ''; this.selectionAnchor = ''; }
  private pruneFileSelection(): void {
    if (!this.selectedIds.length && !this.selectedId) return;
    const selected = new Set(this.selectedIds.length ? this.selectedIds : [this.selectedId]);
    this.selectedIds = this.files.filter((file) => selected.has(file.id)).map((file) => file.id);
    if (!this.selectedIds.includes(this.selectedId)) this.selectedId = this.selectedIds.at(-1) ?? '';
    if (!this.selectedIds.includes(this.selectionAnchor)) this.selectionAnchor = this.selectedId;
  }
  sourceReviewId = $state('');
  logs = $state<LogEntry[]>([]);
  ready = $state(false);
  encoderCapabilities = $state<EncoderCapabilityInfo | null>(null);
  checkingEncoderCapabilities = $state(false);
  encoderCapabilityError = $state('');
  running = $state(false);
  private liveJobs = $state.raw<readonly ActiveConversionJob[]>([]);
  get activeJobs(): readonly ActiveConversionJob[] {
    return this.liveJobs;
  }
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
  private errorValue = $state('');
  errorRevision = $state(0);
  get error(): string { return this.errorValue; }
  set error(value: string) {
    this.errorValue = value;
    if (value) this.errorRevision++;
  }
  scanning = $state(false);
  sessionRestoring = $state(false);
  savedForLater = $state<SavedLaterEntry[]>([]);
  savedForLaterErrors = $state<IntakeResult['errors']>([]);
  pendingSavedForLaterIds = $state<string[]>([]);
  savedForLaterBusy = $state(false);
  private savedForLaterRevision = 0;
  restoreSessionBatch(ids: string[], successful: string[], saveSuccessful: boolean, batchId?: number | null): void {
    this.sessionBatchId = batchId ?? null;
    if (batchId != null && ids.length) (this.batchTotals ??= new Map()).set(batchId, ids.length);
    this.sessionBatchIds = ids;
    this.sessionSuccessfulIds = new Set(successful);
    this.sessionSaveSuccessful = saveSuccessful;
  }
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
    this.settings = readPanelSizes(this.settings);
  }
  private addLog(level: string, message: string, extra: Partial<Pick<LogEntry, 'fileResultId' | 'moveRetryId' | 'moveCandidate' | 'batchId' | 'batchTotal'>> = {}): void {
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
      this.settings = readPanelSizes(initial.settings);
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
      void this.refreshSavedForLater();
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
      this.settings = readPanelSizes(initial.settings);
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
    cachePanelSizes(settings);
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
    if (this.sessionRestoring || this.scanning || this.running || this.preflight || this.savedForLaterBusy) return;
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
    if (this.savedForLaterBusy) return;
    await this.perform(async () => {
      const saved = await window.desktop.loadQueue();
      if (!saved) return;
      this.files = saved.intake.files;
      this.deselectFiles();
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
  async refreshSavedForLater(): Promise<void> {
    if (!window.desktop?.listSavedForLater) return;
    const revision = ++this.savedForLaterRevision;
    try {
      const entries = await window.desktop.listSavedForLater();
      if (revision === this.savedForLaterRevision) this.savedForLater = entries;
    } catch (error) {
      if (revision === this.savedForLaterRevision) {
        this.savedForLaterErrors = [{ path: '', message: error instanceof Error ? error.message : String(error) }];
      }
    }
  }
  private async saveSucceededForLater(ids: string[]): Promise<void> {
    if (this.savedForLaterBusy) return;
    this.savedForLaterBusy = true;
    this.savedForLaterRevision++;
    this.pendingSavedForLaterIds = [...ids];
    this.savedForLaterErrors = [];
    try {
      if (!window.desktop?.saveForLater) throw new Error('Saved for later is unavailable.');
      const saved = await window.desktop.saveForLater(ids);
      this.savedForLater = saved.entries;
      this.savedForLaterErrors = saved.errors;
      const accepted = new Set(saved.savedIds);
      this.pendingSavedForLaterIds = ids.filter((id) => !accepted.has(id));
      this.files = this.files.filter((file) => !accepted.has(file.id) || this.statuses[file.id] !== 'success');
      this.pruneFileSelection();
      if (saved.errors.length) this.error = `${saved.errors.length} converted file(s) could not be saved for later. Review the saved list for details.`;
      else if (this.error.startsWith('Could not save converted files for later:') || this.error.includes('could not be saved for later. Review the saved list')) this.error = '';
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.savedForLaterErrors = [{ path: '', message }];
      this.error = `Could not save converted files for later: ${message}`;
      this.addLog('warning', this.error);
    } finally {
      this.savedForLaterBusy = false;
    }
  }
  async retrySaveSucceededForLater(): Promise<void> {
    if (this.running || this.savedForLaterBusy || !this.pendingSavedForLaterIds.length) return;
    await this.saveSucceededForLater([...this.pendingSavedForLaterIds]);
  }
  async saveSelectedForLater(): Promise<void> {
    const ids = this.selectedFileIds;
    if (!ids.length || this.running || this.scanning || this.sessionRestoring || this.originalReviewBusy || this.savedForLaterBusy || this.preflight) return;
    if (window.desktop?.cancelBackgroundMoves && !await this.stopBackgroundMoves(ids)) return;
    const selected = new Set(ids);
    const files = this.files.filter((file) => selected.has(file.id));
    this.savedForLaterBusy = true;
    this.savedForLaterRevision++;
    this.savedForLaterErrors = [];
    try {
      const saved = await window.desktop.saveQueuedForLater({ fileIds: ids, ...this.reviewOptions(files) });
      this.savedForLater = saved.entries;
      this.savedForLaterErrors = saved.errors;
      const accepted = new Set(saved.savedIds);
      this.files = this.files.filter((file) => !accepted.has(file.id));
      this.selectedIds = this.selectedFileIds.filter((id) => !accepted.has(id));
      this.selectedId = this.selectedIds[0] ?? '';
      if (accepted.has(this.sourceReviewId)) this.sourceReviewId = '';
      this.statuses = Object.fromEntries(Object.entries(this.statuses).filter(([id]) => !accepted.has(id)));
      if (saved.errors.length) this.error = `${saved.errors.length} file(s) could not be saved for later. Open Saved for later for details.`;
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.savedForLaterErrors = [{ path: '', message }];
      this.error = `Could not save files for later: ${message}`;
    } finally {
      this.savedForLaterBusy = false;
    }
  }
  dismissPendingSavedForLater(): void {
    if (this.running || this.savedForLaterBusy) return;
    this.pendingSavedForLaterIds = [];
    this.savedForLaterErrors = [];
    if (this.error.toLowerCase().includes('saved for later') || this.error.toLowerCase().includes('save converted files for later')) this.error = '';
  }
  async restoreSavedForLater(ids: string[]): Promise<void> {
    if (!ids.length || this.running || this.scanning || this.sessionRestoring || this.originalReviewBusy || this.savedForLaterBusy || this.preflight) return;
    this.savedForLaterBusy = true;
    this.savedForLaterRevision++;
    this.savedForLaterErrors = [];
    try {
      const result = await window.desktop.restoreSavedForLater(ids, this.files.map((file) => file.id));
      this.savedForLater = result.entries;
      this.savedForLaterErrors = result.intake.errors;
      if (result.intake.files.length) {
        const restored = new Set(result.intake.files.map((file) => file.id));
        const statuses = { ...this.statuses };
        const results = { ...this.results };
        for (const id of restored) { delete statuses[id]; delete results[id]; }
        this.statuses = statuses;
        this.results = results;
        this.restoredReviewIds = this.restoredReviewIds.filter((id) => !restored.has(id));
        this.mergeFiles(result.intake.files, true);
      }
      if (result.intake.errors.length) this.error = `${result.intake.errors.length} saved file(s) could not be restored. See Saved for later for details.`;
    } catch (error) {
      this.savedForLaterErrors = [{ path: '', message: error instanceof Error ? error.message : String(error) }];
    } finally {
      this.savedForLaterBusy = false;
    }
  }
  async forgetSavedForLater(ids: string[]): Promise<void> {
    if (!ids.length || this.running || this.scanning || this.sessionRestoring || this.originalReviewBusy || this.savedForLaterBusy || this.preflight) return;
    this.savedForLaterBusy = true;
    this.savedForLaterRevision++;
    this.savedForLaterErrors = [];
    try { this.savedForLater = await window.desktop.forgetSavedForLater(ids); }
    catch (error) { this.savedForLaterErrors = [{ path: '', message: error instanceof Error ? error.message : String(error) }]; }
    finally { this.savedForLaterBusy = false; }
  }
  async recoverQueue(includeInterrupted = false): Promise<void> {
    if (this.savedForLaterBusy) return;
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
    if (this.savedForLaterBusy) return;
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
  /** Rebuild the displayed inventory after permanent cleanup, including partial outcomes. */
  async refreshAfterRecoveryCleanup(complete: boolean, canClearSession: () => boolean = () => true): Promise<boolean> {
    this.originalRetryRevision++;
    this.checkingOriginalRetries = false;
    this.originalReviewBusy = true;
    let clearedSession = false;
    try {
      const initial = await window.desktop.bootstrap();
      this.originalRetryRevision++;
      clearedSession = complete && canClearSession();
      if (clearedSession) {
        this.sessionOriginalReviews = {};
        for (const entry of this.logs) {
          delete entry.moveRetryId;
          delete entry.moveCandidate;
        }
      }
      this.originalReviews = initial.originalReviews ?? [];
      this.archivedQueues = initial.archivedQueues ?? [];
      this.previousResults = initial.previousResults ?? [];
      this.recoveryEntries = initial.recoveryEntries ?? [];
      this.recycleReviews = initial.recycleReviews ?? [];
      this.recoverableQueue = initial.recoverableQueue ?? null;
      this.archivedReview = null;
      this.recoverySkippedIds = [];
      this.info = initial.info;
    } finally {
      this.originalReviewBusy = false;
    }
    await this.refreshOriginalRetries();
    return clearedSession;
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
  async removeSelected(): Promise<void> {
    const ids = this.selectedFileIds;
    if (this.running || this.savedForLaterBusy || !ids.length) return;
    if (window.desktop?.cancelBackgroundMoves && !await this.stopBackgroundMoves(ids)) return;
    const selected = new Set(ids);
    this.files = this.files.filter((file) => !selected.has(file.id));
    this.deselectFiles();
    if (selected.has(this.sourceReviewId)) this.sourceReviewId = '';
    this.statuses = Object.fromEntries(Object.entries(this.statuses).filter(([id]) => !selected.has(id)));
    const removedReviews = new Set(this.restoredReviewIds.filter((id) => selected.has(id)));
    this.restoredReviewIds = this.restoredReviewIds.filter((id) => !selected.has(id));
    this.results = Object.fromEntries(Object.entries(this.results).filter(([id]) => !removedReviews.has(id)));
  }
  private async stopBackgroundMoves(fileIds: string[] | null): Promise<boolean> {
    const cancel = window.desktop?.cancelBackgroundMoves;
    if (!cancel) return true;
    if (this.originalReviewBusy) return false;
    this.originalReviewBusy = true;
    try {
      await cancel(fileIds);
      return true;
    } catch (error) {
      this.error = `Could not stop pending original moves: ${error instanceof Error ? error.message : String(error)}`;
      return false;
    } finally {
      this.originalReviewBusy = false;
    }
  }
  async removeFile(id: string): Promise<void> {
    if (this.running || this.savedForLaterBusy || !id) return;
    if (window.desktop?.cancelBackgroundMoves && !await this.stopBackgroundMoves([id])) return;
    this.files = this.files.filter((file) => file.id !== id);
    this.selectedIds = this.selectedIds.filter((entry) => entry !== id);
    if (this.selectedId === id) this.selectedId = this.selectedIds.at(-1) ?? '';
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
  async clearFiles(): Promise<void> {
    if (this.running || this.savedForLaterBusy) return;
    if (window.desktop?.cancelBackgroundMoves && !await this.stopBackgroundMoves(null)) return;
    this.files = [];
    this.deselectFiles();
    this.sourceReviewId = '';
    this.statuses = {};
    this.restoredReviewIds = [];
  }
  async selectEncoder(): Promise<void> {
    await this.perform(async () => {
      const file = await window.desktop.selectEncoder();
      if (file) {
        const unchanged = this.settings.cjxlPath === file;
        this.updateSettings({ ...this.settings, cjxlPath: file });
        this.info = { ...this.info, encoderExists: true };
        if (unchanged) void this.refreshEncoderCapabilities();
      }
    });
  }
  async useBundledEncoder(): Promise<void> {
    const path = this.info.bundledEncoderPath;
    if (!path) return;
    const unchanged = this.settings.cjxlPath === path;
    this.updateSettings({ ...this.settings, cjxlPath: path });
    await this.waitForSettingsSave();
    await this.perform(async () => {
      const { info } = await window.desktop.bootstrap();
      if (this.settings.cjxlPath === path) {
        this.info = info;
        if (unchanged) void this.refreshEncoderCapabilities();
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
    await this.saveQueue;
    await this.perform(async () => {
      this.settings = await window.desktop.resetSettings();
      cachePanelSizes(this.settings);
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
        cachePanelSizes(imported);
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
      ? this.files.filter((file) => ['error', 'needs-review', 'reviewed'].includes(this.statuses[file.id]))
      : this.startableFiles;
    if (!candidates.length) return;
    const files = candidates;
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
    if (this.sessionRestoring || this.scanning || this.running || this.originalReviewBusy || this.savedForLaterBusy || this.preflight) return;
    if (this.pendingSavedForLaterIds.length) {
      this.error = 'Open Saved for later to retry or dismiss the unsaved entries before starting another batch.';
      return;
    }
    const preview = this.planBatch(failedOnly)?.preview;
    if (!preview) return;
    this.preflight = preview;
  }
  cancelPreflight(): void {
    this.preflight = null;
  }
  async continueBatch(): Promise<void> {
    const previous = this.preflight;
    if (!previous || previous.checkingPublication || previous.blockers.length || this.confirming || this.pendingSavedForLaterIds.length) return;
    this.confirming = true;
    try {
      await this.saveQueue;
    } finally {
      this.confirming = false;
    }
    if (this.preflight !== previous || this.scanning || this.running || this.originalReviewBusy || this.savedForLaterBusy) return;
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
    this.liveJobs = [];
    this.completed = 0;
    this.staged = 0;
    this.staging = true;
    this.total = files.length;
    this.running = true;
    this.sessionPendingIds = files.map((file) => file.id);
    this.sessionBatchIds = files.map((file) => file.id);
    this.sessionBatchId = null;
    this.sessionSuccessfulIds.clear();
    this.sessionSaveSuccessful = this.clearSuccessful;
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
        reviewedSourcePaths: Object.fromEntries(files.map((file) => [file.id, file.path])),
        ...(this.sessionSaveSuccessful ? { saveSuccessfulForLater: true } : {}),
        settings: s,
        ...this.reviewOptions(files)
      });
    } catch (error) {
      this.running = false;
      this.liveJobs = [];
      this.staging = false;
      this.sessionPendingIds = [];
      this.sessionBatchIds = [];
      this.sessionSuccessfulIds.clear();
      this.error = error instanceof Error ? error.message : typeof error === 'string' && error.trim() ? error : 'Could not start conversion.';
      this.addLog('error', `Batch could not start: ${this.error}`);
      void this.refreshOriginalRetries();
    }
  }
  get startableFiles(): InputFile[] {
    const remaining = this.remainingFiles;
    return remaining.length ? remaining : this.files;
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
    if (file && /\.(?:iff|exr)$/i.test(file.path)) this.sourceReviewId = id;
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
    const pending = this.sessionOriginalReviews[id]?.review;
    try {
      const updated = await this.perform(() => window.desktop.retryOriginal(id));
      if (!updated) {
        if (pending?.retryAction === 'move')
          this.addLog('warning', `${pending.sourcePath}: Move retry: ${this.error}`, { moveRetryId: id });
        return;
      }
      this.originalReviews = this.originalReviews.map((entry) => entry.id === id ? updated : entry);
      if (this.sessionOriginalReviews[id]) this.sessionOriginalReviews[id] = { review: updated, canMove: false };
      this.applyOriginalLocation(updated, 'retry');
      if (updated.status === 'moved') this.addLog('info', `${updated.sourcePath}: Original moved to ${updated.destinationPath}.`);
    } finally {
      this.originalRetryRevision++;
      this.originalReviewBusy = false;
      if (pending?.retryStorage) await this.refreshOriginalRetries();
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
      this.pruneFileSelection();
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
    this.pruneFileSelection();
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
      this.pruneFileSelection();
      this.liveFiles.delete(file.id);
    }
  }
  async exportResults(saved?: ConversionResult[]): Promise<void> {
    const entries = saved ? $state.snapshot(saved) : Object.values($state.snapshot(this.results));
    await this.perform(() => window.desktop.exportResults(entries));
  }
  handleConversion(event: ConversionEvent): void {
    const batchId = 'batchId' in event && typeof event.batchId === 'number' && Number.isSafeInteger(event.batchId) ? event.batchId : undefined;
    const totals = (this.batchTotals ??= new Map<number, number>());
    if (batchId !== undefined && 'total' in event && Number.isSafeInteger(event.total) && event.total > 0) totals.set(batchId, event.total);
    const batchTotal = batchId !== undefined ? totals.get(batchId) : undefined;
    const batchContext = { ...(batchId !== undefined ? { batchId } : {}), ...(batchTotal !== undefined ? { batchTotal } : {}) };
    if (event.type === 'job-started') {
      if (this.running) {
        const { fileId, name, sourcePath, phase, startedAtMs } = event;
        this.liveJobs = [...this.liveJobs.filter((job) => job.fileId !== fileId), { fileId, name, sourcePath, phase, startedAtMs }];
      }
      return;
    }
    if (event.type === 'job-ended') {
      this.removeActiveJob(event.fileId);
      return;
    }
    if (event.type === 'original-moved' || event.type === 'original-invalidated') {
      if (event.type === 'original-moved') void this.refreshSavedForLater();
      const file = this.files.find((entry) => entry.id === event.fileId);
      if (!file) return;
      const normal = (path: string): string => path.replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '').replace(/\//g, '\\').toLowerCase();
      // A retry response may have applied the destination before its move event arrives.
      if (event.type === 'original-invalidated' ||
          (normal(file.path) !== normal(event.oldPath) && normal(file.path) !== normal(event.newPath))) {
        this.files = this.files.filter((entry) => entry.id !== event.fileId);
        this.pruneFileSelection();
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
      if (batchId !== undefined) this.sessionBatchId = batchId;
      this.addLog('info', event.completed === 0
        ? `Checking source files and planning output paths (${event.total} files).`
        : `Checked ${event.completed} of ${event.total} source files.`, batchContext);
    }
    if (event.type === 'started') {
      if (batchId !== undefined) this.sessionBatchId = batchId;
      this.liveJobs = [];
      this.staging = true;
      this.staged = 0;
      this.completed = 0;
      this.originalLogBatch++;
      this.total = event.total;
      this.addLog('info', `Started batch: ${event.total} files.`, batchContext);
    }
    if (event.type === 'warning') this.addLog('warning', `${event.name}: ${event.message}`, batchContext);
    if (event.type === 'file') {
      if (event.status === 'success') this.sessionSuccessfulIds.add(event.fileId);
      else if (event.status !== 'running') this.sessionSuccessfulIds.delete(event.fileId);
      if (event.status !== 'running') {
        this.removeActiveJob(event.fileId);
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
          publicationId: event.publicationId,
          inputBytes: event.inputBytes,
          outputBytes: event.outputBytes,
          original: event.original,
          reviewIssue: event.reviewIssue
        };
      this.addLog(
        event.status,
        `${event.name}: ${event.message}${event.sourcePath ? `\nSource: ${event.sourcePath}` : ''}${event.outputPath ? `\nOutput: ${event.outputPath}` : ''}`,
        { ...batchContext, ...(event.fileId && event.status !== 'running' ? { fileResultId: event.fileId } : {}) }
      );
      if (event.original) {
        this.addLog(
          ['blocked', 'failed', 'uncertain'].includes(event.original.status)
            ? 'error'
            : 'info',
          `${event.name}: ${event.original.message}`, batchContext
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
      const output = event.outputPath ?? result?.outputPath;
      const sameResult = result?.status === 'success' && !!result.outputPath &&
        (!event.outputPath || logPathKey(event.outputPath) === logPathKey(result.outputPath)) &&
        (!event.publicationId || event.publicationId === (result.publicationId ?? result.original?.publicationId));
      this.addLog(['blocked', 'failed', 'uncertain'].includes(event.status) ? 'warning' : 'info', `${sameResult ? result!.name : event.sourcePath}: ${event.message}`,
        { ...batchContext, ...(event.status === 'blocked' && sameResult && output ? { moveCandidate: { fileId: event.fileId, sourcePath: event.sourcePath, outputPath: output, batch: this.originalLogBatch } } : {}) });
      if (event.status === 'moved' || event.status === 'uncertain') {
        // A background retry may finish after the retry inventory was shown.
        // Remove only records for this exact conversion, and invalidate any
        // inventory request that began before the move completed.
        const refreshWasPending = this.checkingOriginalRetries;
        const completed = new Set(Object.entries(this.sessionOriginalReviews)
          .filter(([, { review }]) => review.fileId === event.fileId &&
            (event.publicationId ? (review.publicationId ?? review.id) === event.publicationId :
              !!sameResult && logPathKey(review.sourcePath) === logPathKey(event.sourcePath) &&
              !!output && logPathKey(review.outputPath) === logPathKey(output)))
          .map(([id]) => id));
        for (const id of completed) delete this.sessionOriginalReviews[id];
        this.originalReviews = this.originalReviews.filter((review) => !completed.has(review.id));
        this.originalRetryRevision++;
        this.checkingOriginalRetries = false;
        if (refreshWasPending) queueMicrotask(() => { void this.refreshOriginalRetries(); });
      }
      if (!sameResult || !result?.outputPath) return;
      const review: OriginalReview = {
        id: event.fileId,
        publicationId: event.publicationId ?? result.publicationId,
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
      this.liveJobs = [];
      this.staging = false;
      this.cancelling = false;
      this.paused = false;
      this.holdUnverifiedSessionFiles();
      void this.refreshOriginalRetries();
      this.error = 'The previous conversion stopped unexpectedly. You can retry the unfinished files.';
    }
    if (event.type === 'finished') {
      this.holdUnverifiedSessionFiles();
      this.running = false;
      this.liveJobs = [];
      this.staging = false;
      this.cancelling = false;
      this.paused = false;
      this.summary = event.summary;
      void this.refreshOriginalRetries();
      if (this.sessionSaveSuccessful) {
        const successful = this.sessionBatchIds.filter((id) => this.sessionSuccessfulIds.has(id));
        if (event.savedForLaterIds !== undefined) {
          const saved = new Set(event.savedForLaterIds);
          this.files = this.files.filter((file) => !saved.has(file.id) || this.statuses[file.id] !== 'success');
          this.pruneFileSelection();
          this.pendingSavedForLaterIds = successful.filter((id) => !saved.has(id));
          if (this.pendingSavedForLaterIds.length) {
            this.error = 'Some converted files were not saved for later. Open Saved for later to retry.';
          }
          void this.refreshSavedForLater();
        } else if (event.savedForLaterError) {
          this.pendingSavedForLaterIds = successful;
          this.savedForLaterErrors = [{ path: '', message: event.savedForLaterError }];
          this.error = `Could not save converted files for later: ${event.savedForLaterError}`;
        } else if (successful.length) {
          // Older restored sessions may lack the native save result.
          void this.saveSucceededForLater(successful);
        }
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
        event.summary.workerFailed ? 'error' : 'info',
        `${event.summary.workerFailed ? 'Batch failed' : event.summary.cancelled ? 'Stopped' : 'Finished'}: ${event.summary.succeeded} converted, ${event.summary.failed} failed, ${event.summary.skipped} skipped${event.summary.needsReview ? `, ${event.summary.needsReview} need review` : ''}.`,
        batchContext
      );
    }
  }
  private removeActiveJob(fileId: string): void {
    if (this.liveJobs.some((job) => job.fileId === fileId)) {
      this.liveJobs = this.liveJobs.filter((job) => job.fileId !== fileId);
    }
  }
  private holdUnverifiedSessionFiles(): void {
    if (!this.sessionPendingIds.length) return;
    const pending = new Set(this.sessionPendingIds);
    this.restoredReviewIds = [...new Set([...this.restoredReviewIds, ...pending])];
    for (const file of this.files) {
      if (!pending.has(file.id)) continue;
      this.statuses[file.id] = 'needs-review';
      this.results[file.id] = { name: file.name, status: 'needs-review', message: 'No conversion outcome was received. You can retry this file.' };
    }
    this.sessionPendingIds = [];
  }
}

