export type Theme = 'dark' | 'light' | 'system';
export type Preset =
  | 'hdr-lossless'
  | 'hdr-balanced'
  | 'default'
  | 'middle'
  | 'screenshot'
  | 'lossless'
  | 'near-lossless'
  | 'custom';
export interface Settings {
  logPanelWidth: number;
  fileQueueHeight: number;
  fileQueueWidth: number;
  cjxlPath: string;
  preset: Preset;
  distance: number;
  effort: number;
  maxJobs: number;
  mathMode: 'vardct' | 'modular';
  forceVardct: boolean;
  progressive: boolean;
  noise: boolean;
  noiseIso: number;
  jpegFallback: boolean;
  appendNames: boolean;
  outputMode: 'original' | 'specific' | 'subfolder';
  outputDir: string;
  subfolder: string;
  existingAction: 'skip' | 'overwrite' | 'rename-old' | 'rename-new';
  theme: Theme;
}
export interface InputFile {
  id: string;
  path: string;
  name: string;
  directory: string;
  extension: string;
  size: number;
}
export interface AppInfo {
  title: string;
  version: string;
  settingsPath: string;
  encoderExists: boolean;
  warning?: string;
}
export interface ThumbnailPreview {
  dataUrl: string;
  width: number;
  height: number;
}
export interface WindowState {
  maximized: boolean;
}
export interface BatchRequest {
  fileIds: string[];
  settings: Settings;
}
export interface BatchSummary {
  succeeded: number;
  failed: number;
  skipped: number;
  cancelled: boolean;
  inputBytes: number;
  outputBytes: number;
  elapsedMs: number;
}
export type ConversionEvent =
  | { type: 'started'; total: number }
  | {
      type: 'file';
      fileId: string;
      name: string;
      status: 'running' | 'success' | 'error' | 'skipped' | 'cancelled';
      message: string;
      outputPath?: string;
      inputBytes?: number;
      outputBytes?: number;
    }
  | { type: 'progress'; completed: number; total: number }
  | { type: 'finished'; summary: BatchSummary };
export type Result<T> = { ok: true; value: T } | { ok: false; error: string };
export interface DesktopApi {
  bootstrap(): Promise<{ info: AppInfo; settings: Settings; window: WindowState }>;
  saveSettings(settings: Settings): Promise<Settings>;
  resetSettings(): Promise<Settings>;
  importSettings(): Promise<Settings | null>;
  openSettings(): Promise<void>;
  openUserData(): Promise<void>;
  selectEncoder(): Promise<string | null>;
  selectOutputDirectory(): Promise<string | null>;
  selectFiles(): Promise<InputFile[]>;
  addDroppedFiles(files: File[]): Promise<InputFile[]>;
  getThumbnail(fileId: string): Promise<ThumbnailPreview | null>;
  startBatch(request: BatchRequest): Promise<void>;
  cancelBatch(): Promise<void>;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<WindowState>;
  close(): Promise<void>;
  onWindowState(listener: (state: WindowState) => void): () => void;
  onConversion(listener: (event: ConversionEvent) => void): () => void;
}
