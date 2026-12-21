import type { OriginalReview } from '../../../shared/types';

/** Combine session and saved reviews using the same rules in every view. */
export function originalReviewList(
  session: Record<string, { review: OriginalReview; canMove: boolean }>,
  saved: OriginalReview[],
  recovery = false
) {
  const active = Object.values(session);
  const activeIds = new Set(active.map(({ review }) => review.id));
  const savedPairs = new Set(active.filter(({ review }) => review.retryStorage)
    .map(({ review }) => JSON.stringify([review.fileId, review.sourcePath, review.outputPath])));
  return [
    ...active.filter(({ review }) => recovery || (review.retryStorage !== 'restored' && review.retryStorage !== 'interrupted'))
      .map((entry) => ({ ...entry, session: true })),
    ...saved.filter((review) => !activeIds.has(review.id) &&
      !savedPairs.has(JSON.stringify([review.fileId, review.sourcePath, review.outputPath])))
      .map((review) => ({ review, canMove: false, session: false }))
  ];
}
