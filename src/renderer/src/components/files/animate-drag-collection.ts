/** Animate visual copies only; the sortable rows and their hit targets stay put. */
export function animateDragCollection(
  list: HTMLElement,
  sourceId: string,
  files: readonly { id: string }[],
  visibleIds: readonly string[],
  previewOffset: { x: number; y: number } = { x: 0, y: 0 }
): { move: (x: number, y: number) => void; stop: () => void } {
  const noop = { move: () => {}, stop: () => {} };
  const doc = list.ownerDocument;
  const view = doc.defaultView;
  if (!view || view.matchMedia?.('(prefers-reduced-motion: reduce)').matches || !doc.body || !('animate' in HTMLElement.prototype)) return noop;
  const indices = new Map(visibleIds.map((id, index) => [id, index]));
  const cards = [...list.querySelectorAll<HTMLElement>('.file-card')];
  const source = cards.find((card) => files[Number(card.getAttribute('aria-posinset')) - 1]?.id === sourceId);
  if (!source) return noop;
  const destination = source.getBoundingClientRect();
  const previewWidth = Math.min(320, Math.max(0, view.innerWidth - 24));
  const tileStep = (previewWidth - 14 + 5) / 4;
  const copies: { element: HTMLElement; animation: Animation; x: number; y: number }[] = [];
  for (const card of cards) {
    const id = files[Number(card.getAttribute('aria-posinset')) - 1]?.id;
    const index = id === undefined ? undefined : indices.get(id);
    if (index === undefined) continue;
    const rect = card.getBoundingClientRect();
    if (!rect.width || !rect.height) continue;
    const wrapper = doc.createElement('div');
    wrapper.setAttribute('aria-hidden', 'true');
    wrapper.setAttribute('inert', '');
    wrapper.className = 'drag-collection-copy';
    Object.assign(wrapper.style, {
      position: 'fixed', left: `${rect.left}px`, top: `${rect.top}px`,
      width: `${rect.width}px`, height: `${rect.height}px`,
      margin: '0', pointerEvents: 'none', zIndex: '2147483646', transformOrigin: 'top left'
    });
    const clone = card.cloneNode(true) as HTMLElement;
    clone.removeAttribute('id');
    clone.querySelectorAll('[id]').forEach((element) => element.removeAttribute('id'));
    Object.assign(clone.style, { width: '100%', height: '100%', margin: '0', boxSizing: 'border-box' });
    wrapper.append(clone);
    doc.body.append(wrapper);
    const x = destination.left + previewOffset.x + .75 * (7 + (index % 4) * tileStep) - rect.left;
    const y = destination.top + previewOffset.y + .75 * (29 + Math.floor(index / 4) * 63) - rect.top;
    const animation = wrapper.animate([
      { transform: 'translate(0, 0) scale(1)', opacity: 0.85 },
      { transform: `translate(${x}px, ${y}px) scale(0.22)`, opacity: 0 }
    ], { duration: 220, easing: 'cubic-bezier(.2,.7,.2,1)', fill: 'forwards' });
    copies.push({ element: wrapper, animation, x, y });
    void animation.finished.catch(() => {}).finally(() => wrapper.remove());
  }
  return {
    move(dx, dy) {
      for (const copy of copies) {
        if (copy.animation.playState !== 'running') continue;
        const effect = copy.animation.effect;
        if (effect && 'setKeyframes' in effect) (effect as KeyframeEffect).setKeyframes([
          { transform: 'translate(0, 0) scale(1)', opacity: 0.85 },
          { transform: `translate(${copy.x + dx}px, ${copy.y + dy}px) scale(0.22)`, opacity: 0 }
        ]);
      }
    },
    stop() { for (const copy of copies) { copy.animation.cancel(); copy.element.remove(); } }
  };
}
