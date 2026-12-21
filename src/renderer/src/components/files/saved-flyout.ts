/** Position the non-modal saved list beside the queue, keeping it in the viewport. */
export function savedFlyout(node: HTMLElement, options: { anchor: HTMLElement; close: () => void }) {
  const queue = options.anchor.closest<HTMLElement>('.queue') ?? options.anchor;
  const place = () => {
    const rect = queue.getBoundingClientRect();
    const margin = 8;
    const width = Math.min(420, Math.max(0, window.innerWidth - margin * 2));
    const left = Math.max(margin, Math.min(rect.right, window.innerWidth - width - margin));
    const top = Math.max(margin, Math.min(rect.top, window.innerHeight - 80));
    node.style.left = `${left}px`;
    node.style.top = `${top}px`;
    node.style.width = `${width}px`;
    node.style.maxHeight = `${Math.max(0, window.innerHeight - top - margin)}px`;
  };
  const keydown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open]')) return;
    event.preventDefault();
    options.close();
  };
  node.showPopover();
  place();
  const observer = new ResizeObserver(place);
  observer.observe(queue);
  window.addEventListener('resize', place);
  document.addEventListener('keydown', keydown);
  return { destroy() {
    document.removeEventListener('keydown', keydown);
    window.removeEventListener('resize', place);
    observer.disconnect();
    node.hidePopover();
  } };
}
