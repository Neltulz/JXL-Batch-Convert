import type { ThumbnailPreview } from '../../../shared/types';
export function validThumbnail(
  preview: ThumbnailPreview | null | undefined
): preview is ThumbnailPreview {
  return !!(
    preview &&
    typeof preview.dataUrl === 'string' &&
    preview.dataUrl.startsWith('data:image/png;base64,') &&
    preview.dataUrl.length <= 350000 &&
    Number.isInteger(preview.width) &&
    Number.isInteger(preview.height) &&
    preview.width >= 1 &&
    preview.height >= 1 &&
    preview.width <= 192 &&
    preview.height <= 192
  );
}
const pendingThumbnails = new Map<string, Promise<ThumbnailPreview | null>>();

export function requestThumbnail(fileId: string): Promise<ThumbnailPreview | null> {
  const pending = pendingThumbnails.get(fileId);
  if (pending) return pending;
  const request = loadThumbnail(fileId);
  pendingThumbnails.set(fileId, request);
  void request.then(() => {
    if (pendingThumbnails.get(fileId) === request) pendingThumbnails.delete(fileId);
  });
  return request;
}

async function loadThumbnail(fileId: string): Promise<ThumbnailPreview | null> {
  try {
    const preview = await window.desktop.getThumbnail(fileId);
    if (!validThumbnail(preview)) {
      if (preview) console.warn('[JXL] Thumbnail response was invalid.', fileId);
      return null;
    }
    return preview;
  } catch (error) {
    console.warn('[JXL] Thumbnail could not be generated.', fileId, error);
    return null;
  }
}

/** Larger, bounded images used only for color-review comparisons. */
export function validColorPreview(
  preview: ThumbnailPreview | null | undefined
): preview is ThumbnailPreview {
  return !!(
    preview &&
    typeof preview.dataUrl === 'string' &&
    preview.dataUrl.startsWith('data:image/png;base64,') &&
    preview.dataUrl.length <= 11200000 &&
    Number.isInteger(preview.width) &&
    Number.isInteger(preview.height) &&
    preview.width >= 1 &&
    preview.height >= 1 &&
    preview.width <= 1024 &&
    preview.height <= 1024
  );
}
