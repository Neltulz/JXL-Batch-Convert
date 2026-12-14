export function createHoverDelay(milliseconds = 500): {
  schedule(key: string, action: () => void): void;
  cancel(): void;
} {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let pending: string | undefined;
  const cancel = (): void => {
    clearTimeout(timer);
    timer = undefined;
    pending = undefined;
  };
  return {
    schedule(key, action) {
      // Pointermove repeats while hovering a row; do not restart the same delay.
      if (timer !== undefined && pending === key) return;
      cancel();
      pending = key;
      timer = setTimeout(() => {
        timer = undefined;
        pending = undefined;
        action();
      }, milliseconds);
    },
    cancel
  };
}
