import type { InputFile, ThumbnailPreview } from '../../shared/types';
import { thumbnailConcurrency } from './resources';
import { SourceInspectionService, type InspectionResult } from './source-inspection-service';

export class ThumbnailService {
  private readonly inspections: SourceInspectionService<ThumbnailPreview>;
  constructor(
    resolve: (id: string) => InputFile,
    render: (file: InputFile, signal: AbortSignal) => Promise<ThumbnailPreview>,
    concurrency = thumbnailConcurrency
  ) {
    this.inspections = new SourceInspectionService(resolve, render, concurrency, 'Preview');
  }
  async get(id: string): Promise<ThumbnailPreview | null> {
    return (await this.inspections.get(id)).value;
  }
  async getFailure(id: string): Promise<string | undefined> {
    return (await this.inspections.get(id)).error;
  }
  getResult(id: string): Promise<InspectionResult<ThumbnailPreview>> {
    return this.inspections.get(id);
  }
  quiesce(id: string): Promise<() => void> {
    return this.inspections.quiesce(id);
  }
  dispose(): void {
    this.inspections.dispose();
  }
}
