export type Theme = 'dark' | 'light' | 'system';
export type Density = 'compact' | 'comfortable' | 'spacious';
export type Preset = 'default' | 'middle' | 'lossless' | 'near-lossless' | 'custom';
export interface Settings {
  density: Density;
  fontScalePercent: number;
  reduceMotion: boolean;
  zoomPercent: number;
  logPanelWidth: number;
  fileQueueHeight: number;
  fileQueueWidth: number;
  recoveryHistoryHeight: number;
  cjxlPath: string;
  preset: Preset;
  outputBitDepth: 'auto' | 8 | 10 | 12 | 16;
  exrAssumeSrgb: boolean;
  assumeUntaggedSrgb: boolean;
  iffColor: 'unknown' | 'srgb' | 'linear-srgb' | 'acescg';
  distance: number;
  showQuality: boolean;
  effort: number;
  maxJobs: number;
  encoderThreads: 'auto' | number;
  manualEncoderThreads: number;
  encoderTimeoutMinutes: number;
  minFreeDiskMiB: number;
  minFreeMemoryMiB: number;
  estimatedJobMemoryMiB: number;
  mathMode: 'vardct' | 'modular';
  forceVardct: boolean;
  progressive: boolean;
  fasterDecoding: number;
  alphaDistance: number;
  keepInvisible: boolean;
  groupOrder: 'auto' | 'scanline' | 'center';
  buffering: 'auto' | 'full' | 'streaming';
  noise: boolean;
  noiseIso: number;
  jpegFallback: boolean;
  compareNearLossless: boolean;
  compareJpegTranscode: boolean;
  compareLosslessThresholdPercent: number;
  appendNames: boolean;
  filenameHdr: boolean;
  filenameMode: boolean;
  filenameBitDepth: boolean;
  filenameColor: boolean;
  filenameProgressive: boolean;
  filenameNoise: boolean;
  stripFilenameBrackets: boolean;

  outputPrefix: string;
  outputSuffix: string;
  copyOutputCreationTime: boolean;
  copyOutputModifiedTime: boolean;
  originalPrefix: string;
  originalSuffix: string;
  originalAction: 'keep' | 'recycle' | 'move' | 'delete';
  originalSubfolder: string;
  protectOriginals: boolean;
  protectedOriginalAction: 'keep' | 'move' | 'archive';
  protectedUseConfiguredSubfolder: boolean;
  protectedOriginalDestination: 'configured' | 'custom' | 'input';
  protectedCustomSubfolder: string;
  archivePreset: 'store' | 'fastest' | 'fast' | 'normal' | 'maximum' | 'ultra';
  archiveThreads: number;
  archiveThumbnail: boolean;
  keepOriginalIfNotSmaller: boolean;
  allowAssumedSrgbOriginalActions: boolean;
  outputMode: 'original' | 'specific' | 'subfolder';
  outputDir: string;
  subfolder: string;
  folderDefaultsVersion: 1;
  existingAction: 'skip' | 'overwrite' | 'rename-old' | 'rename-new';
  theme: Theme;
}
export type ExrColorAssumption = 'linear-srgb' | 'acescg' | 'linear-rec2020' | 'linear-p3';
export type ColorInterpretation = 'require-metadata' | 'srgb' | ExrColorAssumption;
/** Explicit extraction of one RGB channel group from a single-part EXR. */
export interface ExrChannelSelection {
  /** Empty string selects root R/G/B; other values select layer.R/G/B. */
  layer: string;
}
export interface ExrChannelGroup {
  layer: string;
  channels: string[];
  omittedChannels: string[];
}
export interface ExrChannelDiscovery {
  groups: ExrChannelGroup[];
  channels: string[];
  /** Present for file-backed discovery; binds omission warnings to previewed bytes. */
  sourceIdentity?: SourceIdentity;
}
export type ColorReviewIssue =
  | 'exr-missing-color'
  | 'exr-channels'
  | 'iff-unknown-color'
  | 'floating-point-bit-depth'
  | 'exr-lossless-effort'
  | 'source-changed'
  | 'output-uncertain';
export type FileEncodingSettings = Partial<
  Pick<Settings, 'distance' | 'effort' | 'outputBitDepth'>
>;
export interface InputFile {
  id: string;
  path: string;
  name: string;
  directory: string;
  extension: string;
  size: number;
  alphaChannel?: 'none' | 'present';
  /** Explicit per-file interpretation; absence inherits the batch settings. */
  colorInterpretation?: ColorInterpretation;
  iffAlpha?: IffAlphaAssociation;
  encodingOverrides?: FileEncodingSettings;
  exrSelection?: ExrChannelSelection;
  reviewedSourceIdentity?: SourceIdentity;
  relativeDirectory?: string;
  /** Captured before preview reads, for preserving filesystem timestamps. */
  sourceTimes?: { accessNs: string; modifiedNs: string; inode: string; size: number };
}
export interface IntakeResult {
  files: InputFile[];
  errors: { path: string; message: string; fileId?: string; deferred?: boolean }[];
  cancelled: boolean;
}
export interface SavedLaterEntry {
  id: string;
  path: string;
  name: string;
  size: number;
}
export interface SaveForLaterResult {
  entries: SavedLaterEntry[];
  savedIds: string[];
  errors: IntakeResult['errors'];
}
export interface RestoreSavedLaterResult {
  entries: SavedLaterEntry[];
  intake: IntakeResult;
}
export interface AppInfo {
  title: string;
  version: string;
  settingsPath: string;
  encoderExists: boolean;
  bundledEncoderPath?: string;
  recoveryAvailable?: boolean;
  recoveryRegistryState?: 'fresh' | 'not-initialized' | 'legacy-history-unresolved' | 'needs-review';
  cpu?: { model: string; logicalThreads: number; recommendedJobs: number };
  warning?: string;
}
export interface ThumbnailPreview {
  dataUrl: string;
  width: number;
  height: number;
}
export interface ImageMetadata {
  width?: number;
  height?: number;
  bitDepth?: number;
  sampleType?: 'integer' | 'floating-point';
  requiresAutoBitDepth?: boolean;
  channels?: number;
  colorSpace?: string;
  hasIcc?: boolean;
  frameCount?: number;
  isAnimated?: boolean;
  hdr?: 'PQ' | 'HLG' | 'scRGB';
  alphaChannel?: 'none' | 'present';
}
export interface FileDetails {
  metadata: ImageMetadata;
  reviewIssue?: ColorReviewIssue;
  preview?: ThumbnailPreview | null;
  metadataError?: string;
  previewError?: string;
}
export interface PreviewDetails {
  preview: ThumbnailPreview | null;
  previewError?: string;
}
export interface ColorPreviewRequest {
  fileId: string;
  settings: Settings;
  exrSelection?: ExrChannelSelection;
  iffAlpha?: IffAlphaAssociation;
  jxrAssumeSrgb?: boolean;
}
export type IffAlphaAssociation = 'straight' | 'premultiplied';
export interface SourceIdentity {
  device: string;
  inode: string;
  size: number;
  modified: string;
  changed: string;
  sha256: string;
}
export interface ColorChoicePreview extends PreviewDetails {
  interpretation: ColorInterpretation;
  exrSelection?: ExrChannelSelection;
  sourceIdentity?: SourceIdentity;
  iffAlpha?: IffAlphaAssociation;
  previewNote?: string;
}
export interface WindowState {
  maximized: boolean;
}
export interface BatchRequest {
  fileIds: string[];
  settings: Settings;
  colorInterpretations?: Record<string, ColorInterpretation | null>;
  encodingOverrides?: Record<string, FileEncodingSettings | null>;
  exrSelections?: Record<string, ExrChannelSelection | null>;
  reviewedSourceIdentities?: Record<string, SourceIdentity | null>;
  iffAlphaAssociations?: Record<string, IffAlphaAssociation | null>;
}
export type SaveQueuedForLaterRequest = Omit<BatchRequest, 'settings'>;
export interface StartBatchRequest extends BatchRequest {
  reviewedSourcePaths: Record<string, string>;
  saveSuccessfulForLater?: boolean;
}
export interface SavedOutputRequest {
  archivePath?: string;
  resultIndex: number;
  expectedOutputPath: string;
}
export interface BatchSummary {
  workerFailed?: boolean;
  succeeded: number;
  failed: number;
  needsReview?: number;
  skipped: number;
  cancelled: boolean;
  inputBytes: number;
  outputBytes: number;
  elapsedMs: number;
}
export interface OriginalReview {
  id: string;
  publicationId?: string;
  fileId: string;
  sourcePath: string;
  outputPath: string;
  destinationPath?: string;
  stagingPath?: string;
  status: 'pending' | 'kept' | 'moved' | 'archived' | 'recycled' | 'deleted' | 'blocked' | 'failed' | 'uncertain';
  reasons: string[];
  message: string;
  retryAction?: 'move' | 'recycle' | 'delete';
  retryStorage?: 'session' | 'saved' | 'restored' | 'interrupted';
  keepIfNotSmaller?: boolean;
}
export interface OriginalActionResult {
  type: 'original-action-result';
  fileId: string;
  sourcePath: string;
  outputPath?: string;
  publicationId?: string;
  status: OriginalReview['status'];
  message: string;
  destinationPath?: string;
  stagingPath?: string;
  canMove: boolean;
}
export interface OriginalMoveRetryResult {
  id: string;
  review: OriginalReview | null;
  error: string | null;
}
export interface AuthorizedDrop {
  paths: string[];
  position: { x: number; y: number };
}
export interface ConversionResult {
  publicationId?: string;
  name: string;
  status: string;
  message?: string;
  outputPath?: string;
  inputBytes?: number;
  outputBytes?: number;
  original?: OriginalReview;
  reviewIssue?: ColorReviewIssue;
}
export interface EncoderCapabilityInfo {
  encoderPath: string;
  supportedOptions: string[];
}
export interface ActiveConversionJob {
  fileId: string;
  name: string;
  sourcePath: string;
  phase: 'staging' | 'publishing';
  /** Wall-clock start of this processing phase, in Unix milliseconds. */
  startedAtMs?: number;
}
export type ConversionEvent =
  | OriginalActionResult
  | { type: 'preparing'; completed: number; total: number }
  | { type: 'started'; total: number }
  | ({ type: 'job-started' } & ActiveConversionJob)
  | { type: 'job-ended'; fileId: string }
  | {
      type: 'file';
      fileId: string;
      name: string;
      sourcePath?: string;
      status: 'running' | 'success' | 'error' | 'needs-review' | 'skipped' | 'cancelled';
      message: string;
      outputPath?: string;
      publicationId?: string;
      inputBytes?: number;
      outputBytes?: number;
      original?: OriginalReview;
      reviewIssue?: ColorReviewIssue;
    }
  | { type: 'original-review'; entries: OriginalReview[] }
  | { type: 'original-moved'; fileId: string; oldPath: string; newPath: string }
  | { type: 'original-invalidated'; fileId: string }
  | { type: 'warning'; name: string; message: string }
  | { type: 'progress'; completed: number; total: number }
  | { type: 'staging'; completed: number; total: number }
  | { type: 'pause-state'; paused: boolean }
  | { type: 'session-interrupted' }
  | { type: 'finished'; summary: BatchSummary; savedForLaterIds?: string[]; savedForLaterError?: string };
/** Backend-sequenced event for a race-free renderer session restore. */
export type SequencedConversionEvent = ConversionEvent & { batchId: number; sessionSequence: number };
export interface RendererSessionSnapshot {
  batchId: number | null;
  batchFileIds: string[];
  saveSuccessfulForLater?: boolean;
  sequence: number;
  running: boolean;
  paused: boolean;
  cancelling: boolean;
  interrupted: boolean;
  files: InputFile[];
  events: SequencedConversionEvent[];
}
export type Result<T> = { ok: true; value: T } | { ok: false; error: string };
export interface ArchivedQueue {
  id?: string;
  path: string;
  files: { path: string; state: 'pending' | 'active' }[];
  results?: ConversionResult[];
  recoveryEntries?: RecoveryEntry[];
  unreadable?: boolean;
}
/** A read-only on-demand archive assessment; the token is session-scoped. */
export interface ArchivedQueueReview {
  token: string;
  entries: RecoveryEntry[];
}
export interface QueueRecovery {
  intake: IntakeResult;
  /** Restored for explicit user review; these entries must not start automatically. */
  needsReview?: { fileId: string; reviewIssue: ColorReviewIssue; message: string }[];
}
/** Untrusted checkpoint information displayed for review, never action authority. */
export interface RecoveryEntry {
  id: string;
  path: string;
  state: 'pending' | 'active' | 'finished' | 'succeeded' | 'failed' | 'skipped';
  disposition:
    | 'pendingNeedsApproval'
    | 'interruptedNeedsApproval'
    | 'sourceNeedsReview'
    | 'sourceChangedNeedsReview'
    | 'identityUnverified'
    | 'completedForReview'
    | 'artifactNeedsReview';
  reviewIssue: ColorReviewIssue | null;
  artifactKind?: string;
}
/** Untrusted recycle journal entries; these do not authorize any file action. */
export interface RecycleReview {
  id: string;
  disposition: 'intent-outcome-unknown' | 'staged-needs-review' | 'handoff-attempted-unknown' | 'handoff-returned-unverified' | 'invalid-needs-review';
  sourcePath: string | null;
  outputPath: string | null;
  stagingPath: string | null;
  issues: string[];
}
export interface ElectronHistoryPreview {
  profilePath: string;
  consistency: 'unverifiedConcurrentWriter';
  selectionIsNotComprehensive: boolean;
  settings: Settings | null;
  settingsToken: string | null;
  queues: { sourcePath: string; archived: boolean; entries: RecoveryEntry[]; unverifiedResultCount: number }[];
  originalReviews: { id: string; fileId: string; sourcePath: string; outputPath: string; destinationPath: string | null; stagingPath: string | null; conversion: string; action: string; phase: string; recordedStatus: string; message: string; reasons: string[]; dismissed: boolean; identityUnverified: boolean }[];
  issues: { name: string; message: string }[];
}
export type DiagnosticCopyRequest = {
  kind: 'short' | 'verbose';
  issuesOnly?: boolean;
  entries: { level: string; message: string }[];
  error?: string;
};
/** A read-only, backend-issued snapshot for permanent recovery cleanup. */
export interface RecoveryCleanupItem {
  path: string;
  category: string;
  bytes: number;
  directory: boolean;
  entries: { path: string; state: string }[];
  warning: string | null;
}
export interface RecoveryCleanupPreview { token: string; items: RecoveryCleanupItem[]; retained: string[] }
export interface RecoveryCleanupResult { deleted: number; failures: { path: string; error: string }[] }
export type HelpDestination = 'project' | 'releases' | 'issues';
export interface DesktopApi {
  previewElectronHistory(): Promise<ElectronHistoryPreview | null>;
  importPreviewedElectronSettings(token: string): Promise<Settings>;
  copyDiagnostics(request: DiagnosticCopyRequest): Promise<void>;
  bootstrap(): Promise<{
    info: AppInfo;
    settings: Settings;
    window: WindowState;
    originalReviews?: OriginalReview[];
    recoverableQueue?: {
      pending: number;
      uncertain: number;
      finished: number;
      needsReview?: number;
    };
    archivedQueues?: ArchivedQueue[];
    previousResults?: ConversionResult[];
    recoveryEntries?: RecoveryEntry[];
    recycleReviews?: RecycleReview[];
  }>;
  saveSettings(settings: Settings): Promise<Settings>;
  resetSettings(): Promise<Settings>;
  importSettings(): Promise<Settings | null>;
  openSettings(): Promise<void>;
  openUserData(): Promise<void>;
  openHelpLink(destination: HelpDestination): Promise<void>;
  selectEncoder(): Promise<string | null>;
  getEncoderCapabilities(): Promise<EncoderCapabilityInfo>;
  selectOutputDirectory(): Promise<string | null>;
  authorizeOutputDirectory(path: string): Promise<string | null>;
  authorizeSelectedInputDirectory(fileId: string): Promise<string | null>;
  selectFiles(): Promise<IntakeResult>;
  selectFolder(): Promise<IntakeResult>;
  cancelIntake(): Promise<void>;
  addDroppedFiles(files: File[]): Promise<IntakeResult>;
  addDroppedPaths(paths: string[]): Promise<IntakeResult>;
  getThumbnail(fileId: string): Promise<ThumbnailPreview | null>;
  getFileDetails(fileId: string): Promise<FileDetails>;
  getPreviewDetails(fileId: string): Promise<PreviewDetails>;
  getColorPreviews(request: ColorPreviewRequest): Promise<ColorChoicePreview[]>;
  getExrChannels(fileId: string): Promise<ExrChannelDiscovery>;
  cancelColorPreviews(fileId: string): Promise<void>;
  outputPublicationBlocked(): Promise<boolean>;
  restoreRendererSession(request: { fileIds: string[] }): Promise<RendererSessionSnapshot>;
  startBatch(request: StartBatchRequest): Promise<void>;
  cancelBatch(): Promise<void>;
  setBatchPaused(paused: boolean): Promise<void>;
  revealOutput(fileId: string): Promise<void>;
  revealSavedOutput(request: SavedOutputRequest): Promise<void>;
  saveQueue(request: BatchRequest): Promise<boolean>;
  loadQueue(): Promise<{ intake: IntakeResult; settings: Settings } | null>;
  listSavedForLater(): Promise<SavedLaterEntry[]>;
  saveForLater(ids: string[]): Promise<SaveForLaterResult>;
  saveQueuedForLater(request: SaveQueuedForLaterRequest): Promise<SaveForLaterResult>;
  restoreSavedForLater(ids: string[], activeIds: string[]): Promise<RestoreSavedLaterResult>;
  forgetSavedForLater(ids: string[]): Promise<SavedLaterEntry[]>;
  dismissOriginalReviews(ids: string[]): Promise<void>;
  retryOriginal(id: string): Promise<OriginalReview>;
  retryOriginalMoves(ids: string[]): Promise<OriginalMoveRetryResult[]>;
  cancelBackgroundMoves?(fileIds: string[] | null): Promise<void>;
  listRetryOriginals(): Promise<OriginalReview[]>;
  reviewOriginal(
    id: string,
    action: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<OriginalReview>;
  recoverQueue(includeInterrupted?: boolean, excludeIds?: string[]): Promise<QueueRecovery | null>;
  reviewArchivedQueue?(id: string): Promise<ArchivedQueueReview>;
  recoverArchivedQueue?(token: string, includeInterrupted?: boolean, excludeIds?: string[]): Promise<QueueRecovery>;
  initializeRecoveryRegistry(choice: 'acknowledge-unknown-history'): Promise<'legacy-history-unresolved'>;
  inspectRecoveryEntry(id: string): Promise<RecoveryEntry>;
  archiveQueue(): Promise<string | undefined>;
  clearPreviousResults(): Promise<void>;
  clearArchivedQueues(): Promise<void>;
  previewRecoveryCleanup(): Promise<RecoveryCleanupPreview>;
  commitRecoveryCleanup(token: string): Promise<RecoveryCleanupResult>;
  exportResults(entries: ConversionResult[]): Promise<boolean>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<WindowState>;
  close(): Promise<void>;
  onWindowState(listener: (state: WindowState) => void): () => void;
  onConversion(listener: (event: ConversionEvent) => void): () => void;
  subscribeConversion(listener: (event: SequencedConversionEvent) => void): Promise<() => void>;
}

