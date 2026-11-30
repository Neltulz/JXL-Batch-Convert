import type { ThumbnailPreview } from '../../../shared/types';
export async function requestThumbnail(fileId: string): Promise<ThumbnailPreview | null> {
  try {
    const preview = await window.desktop.getThumbnail(fileId);
    if (
      !preview ||
      !preview.dataUrl.startsWith('data:image/png;base64,') ||
      preview.dataUrl.length > 350000 ||
      !Number.isInteger(preview.width) ||
      !Number.isInteger(preview.height) ||
      preview.width < 1 ||
      preview.height < 1 ||
      preview.width > 192 ||
      preview.height > 192
    )
      return null;
    return preview;
  } catch {
    return null;
  }
}
