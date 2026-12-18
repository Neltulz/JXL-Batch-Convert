import { afterEach, vi } from 'vitest';

vi.mock('@tauri-apps/api/webview', async () => {
  const { listen, listenAuthorizedDrop } = await import('./native-drop');
  return { getCurrentWebview: () => ({ onDragDropEvent: listen, listen: listenAuthorizedDrop }) };
});

afterEach(() => {
  for (const group of ['main', 'encoding', 'output'])
    localStorage.removeItem(`jxl-batch-convert.active-tab.${group}`);
});
