import { AppController } from './controller.svelte';

// Keep the live controller and its in-flight initialization even when this module
// itself is invalidated by HMR. A full reload starts a new backend bootstrap.
type ModelState = { appModel: AppController; initialization?: Promise<void>; cursor: { sequence: number; restored?: boolean } };
const hotState = import.meta.hot?.data as { modelState?: ModelState } | undefined;
const modelState = hotState?.modelState ?? { appModel: new AppController(), cursor: { sequence: 0 } };
export const appModel = modelState.appModel;
export const sessionCursor = (modelState.cursor ??= { sequence: 0 });

export function initializeAppModel(): Promise<void> {
  if (appModel.ready) return Promise.resolve();
  if (!modelState.initialization) {
    modelState.initialization = appModel.initialize().finally(() => {
      modelState.initialization = undefined;
    });
  }
  return modelState.initialization;
}

if (import.meta.hot) {
  import.meta.hot.dispose((data) => {
    data.modelState = modelState;
  });
}
