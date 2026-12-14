import { AppController } from './controller.svelte';

// Keep the live controller when the root Svelte component is replaced by HMR.
export const appModel = new AppController();
let initialization: Promise<void> | undefined;

export function initializeAppModel(): Promise<void> {
  if (appModel.ready) return Promise.resolve();
  if (!initialization) {
    initialization = appModel.initialize().finally(() => {
      initialization = undefined;
    });
  }
  return initialization;
}
