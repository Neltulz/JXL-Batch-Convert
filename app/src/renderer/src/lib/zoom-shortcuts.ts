export function bindZoomShortcuts(
  target: Window,
  step: (direction: number) => void,
  reset: () => void
): () => void {
  const key = (event: KeyboardEvent): void => {
    if (!event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key === '+' || event.key === '=' || event.code === 'NumpadAdd') {
      event.preventDefault();
      step(1);
    } else if (event.key === '-' || event.code === 'NumpadSubtract') {
      event.preventDefault();
      step(-1);
    } else if (event.key === '0' || event.code === 'Numpad0') {
      event.preventDefault();
      reset();
    }
  };
  const wheel = (event: WheelEvent): void => {
    if (!event.ctrlKey || !event.deltaY) return;
    event.preventDefault();
    step(event.deltaY < 0 ? 1 : -1);
  };
  target.addEventListener('keydown', key);
  target.addEventListener('wheel', wheel, { passive: false });
  return () => {
    target.removeEventListener('keydown', key);
    target.removeEventListener('wheel', wheel);
  };
}
