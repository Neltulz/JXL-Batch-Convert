/** Offset inside the drag library's source-sized overlay, keeping the preview by the pointer. */
export function dragPreviewOffset(
  rect: Pick<DOMRect, 'left' | 'top'>,
  pointer: { x: number; y: number } | null,
  transform: { x: number; y: number }
): { x: number; y: number } {
  if (!pointer) return { x: 0, y: 0 };
  return { x: pointer.x - rect.left - transform.x + 12, y: pointer.y - rect.top - transform.y + 12 };
}
