import { afterEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  listen: vi.fn(),
  resized: vi.fn(),
  maximized: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onResized: mocks.resized,
    isMaximized: mocks.maximized,
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({}) }));
import { installTauriBridge } from "../../src/renderer/src/lib/tauri-bridge";

afterEach(() => {
  vi.resetAllMocks();
  Reflect.deleteProperty(window, "desktop");
});

it("ignores events after disposal while subscription registration is pending", async () => {
  let callback!: (event: { payload: unknown }) => void;
  let finish!: (cleanup: () => void) => void;
  const cleanup = vi.fn();
  mocks.listen.mockImplementation((_name, handler) => {
    callback = handler;
    return new Promise((resolve) => {
      finish = resolve;
    });
  });
  installTauriBridge();
  const listener = vi.fn();
  const dispose = window.desktop.onConversion(listener);
  dispose();
  callback({ payload: {} });
  finish(cleanup);
  await Promise.resolve();
  expect(listener).not.toHaveBeenCalled();
  expect(cleanup).toHaveBeenCalledOnce();
});

it("ignores an in-flight window state response after disposal", async () => {
  let callback!: () => Promise<void>;
  let finish!: (maximized: boolean) => void;
  mocks.resized.mockImplementation((handler) => {
    callback = handler;
    return Promise.resolve(vi.fn());
  });
  mocks.maximized.mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  installTauriBridge();
  const listener = vi.fn();
  const dispose = window.desktop.onWindowState(listener);
  const pending = callback();
  dispose();
  finish(true);
  await pending;
  expect(listener).not.toHaveBeenCalled();
});
