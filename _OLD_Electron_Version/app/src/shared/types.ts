export type Theme = 'dark' | 'light' | 'system';
export type Preset = 'default' | 'middle' | 'screenshot' | 'lossless' | 'near-lossless' | 'custom';
export interface Settings {
  zoomPercent: number;
  logPanelWidth: number;
  fileQueueHeight: number;
  fileQueueWidth: number;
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
  appendNames: boolean;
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
  | 'source-changed';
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
  encodingOverrides?: FileEncodingSettings;
  exrSelection?: ExrChannelSelection;
  reviewedSourceIdentity?: SourceIdentity;
  relativeDirectory?: string;
  /** Captured before preview reads, for preserving filesystem timestamps. */
  sourceTimes?: { accessNs: string; modifiedNs: string; inode: string; size: number };
}
export interface IntakeResult {
  files: InputFile[];
  errors: { path: string; message: string }[];
  cancelled: boolean;
}
export interface AppInfo {
  title: string;
  version: string;
  settingsPath: string;
  encoderExists: boolean;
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
}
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
}
export interface SavedOutputRequest {
  archivePath?: string;
  resultIndex: number;
  expectedOutputPath: string;
}
export interface BatchSummary {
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
  fileId: string;
  sourcePath: string;
  outputPath: string;
  destinationPath?: string;
  stagingPath?: string;
  status: 'pending' | 'kept' | 'moved' | 'archived' | 'recycled' | 'deleted' | 'blocked' | 'failed';
  reasons: string[];
  message: string;
}
export interface ConversionResult {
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
export type ConversionEvent =
  | { type: 'started'; total: number }
  | {
      type: 'file';
      fileId: string;
      name: string;
      status: 'running' | 'success' | 'error' | 'needs-review' | 'skipped' | 'cancelled';
      message: string;
      outputPath?: string;
      inputBytes?: number;
      outputBytes?: number;
      original?: OriginalReview;
      reviewIssue?: ColorReviewIssue;
    }
  | { type: 'original-review'; entries: OriginalReview[] }
  | { type: 'warning'; name: string; message: string }
  | { type: 'progress'; completed: number; total: number }
  | { type: 'pause-state'; paused: boolean }
  | { type: 'finished'; summary: BatchSummary };
export type Result<T> = { ok: true; value: T } | { ok: false; error: string };
export interface ArchivedQueue {
  path: string;
  files: { path: string; state: 'pending' | 'active' }[];
  results?: ConversionResult[];
  unreadable?: boolean;
}
export interface QueueRecovery {
  intake: IntakeResult;
  settings: Settings;
  /** Restored for explicit user review; these entries must not start automatically. */
  needsReview?: { fileId: string; reviewIssue: ColorReviewIssue; message: string }[];
}
export type DiagnosticCopyRequest = {
  kind: 'short' | 'verbose';
  issuesOnly?: boolean;
  entries: { level: string; message: string }[];
  error?: string;
};
export interface DesktopApi {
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
  }>;
  saveSettings(settings: Settings): Promise<Settings>;
  resetSettings(): Promise<Settings>;
  importSettings(): Promise<Settings | null>;
  openSettings(): Promise<void>;
  openUserData(): Promise<void>;
  selectEncoder(): Promise<string | null>;
  getEncoderCapabilities(): Promise<EncoderCapabilityInfo>;
  selectOutputDirectory(): Promise<string | null>;
  selectFiles(): Promise<IntakeResult>;
  selectFolder(): Promise<IntakeResult>;
  cancelIntake(): Promise<void>;
  addDroppedFiles(files: File[]): Promise<IntakeResult>;
  getThumbnail(fileId: string): Promise<ThumbnailPreview | null>;
  getFileDetails(fileId: string): Promise<FileDetails>;
  getPreviewDetails(fileId: string): Promise<PreviewDetails>;
  getColorPreviews(request: ColorPreviewRequest): Promise<ColorChoicePreview[]>;
  getExrChannels(fileId: string): Promise<ExrChannelDiscovery>;
  cancelColorPreviews(fileId: string): Promise<void>;
  startBatch(request: BatchRequest): Promise<void>;
  cancelBatch(): Promise<void>;
  setBatchPaused(paused: boolean): Promise<void>;
  revealOutput(fileId: string): Promise<void>;
  revealSavedOutput(request: SavedOutputRequest): Promise<void>;
  saveQueue(request: BatchRequest): Promise<boolean>;
  loadQueue(): Promise<{ intake: IntakeResult; settings: Settings } | null>;
  dismissOriginalReviews(ids: string[]): Promise<void>;
  retryOriginal(id: string): Promise<OriginalReview>;
  reviewOriginal(
    id: string,
    action: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<OriginalReview>;
  recoverQueue(includeInterrupted?: boolean): Promise<QueueRecovery | null>;
  archiveQueue(): Promise<string | undefined>;
  clearPreviousResults(): Promise<void>;
  clearArchivedQueues(): Promise<void>;
  exportResults(entries: ConversionResult[]): Promise<boolean>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<WindowState>;
  close(): Promise<void>;
  onWindowState(listener: (state: WindowState) => void): () => void;
  onConversion(listener: (event: ConversionEvent) => void): () => void;
}
