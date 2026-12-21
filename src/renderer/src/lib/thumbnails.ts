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
type ThumbnailResult = { preview: ThumbnailPreview | null; error?: string };
const pendingThumbnails = new Map<string, Promise<ThumbnailResult>>();

export function requestThumbnail(fileId: string): Promise<ThumbnailResult> {
  const pending = pendingThumbnails.get(fileId);
  if (pending) return pending;
  const request = loadThumbnail(fileId);
  pendingThumbnails.set(fileId, request);
  void request.then(() => {
    if (pendingThumbnails.get(fileId) === request) pendingThumbnails.delete(fileId);
  });
  return request;
}

async function loadThumbnail(fileId: string): Promise<ThumbnailResult> {
  try {
    const preview = await window.desktop.getThumbnail(fileId);
    if (!validThumbnail(preview)) {
      if (preview) console.warn('[JXL] Thumbnail response was invalid.', fileId);
      return {
        preview: null,
        error: preview
          ? 'The thumbnail response was invalid.'
          : 'Thumbnail generation is not supported for this format yet.'
      };
    }
    return { preview };
  } catch (error) {
    console.warn('[JXL] Thumbnail could not be generated.', fileId, error);
    const message = error instanceof Error ? error.message : typeof error === 'string' ? error : '';
    const known = [
      'File is being modified; preview unavailable.',
      'Preview queue is full; please retry.',
      'Preview service unavailable.',
      'Preview cancelled.',
      'The bundled preview decoder is unavailable.'
    ];
    return {
      preview: null,
      error: known.includes(message) ? message : 'Thumbnail generation failed. No specific reason is available.'
    };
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
