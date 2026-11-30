export interface WindowControls {
  isMaximized(): boolean;
  maximize(): void;
  unmaximize(): void;
}
export function toggleMaximize(window: WindowControls): { maximized: boolean } {
  const maximized = !window.isMaximized();
  if (!maximized) window.unmaximize();
  else window.maximize();
  // Native state events provide the authoritative result after the OS transition.
  return { maximized };
}
