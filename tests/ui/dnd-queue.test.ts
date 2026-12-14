import { afterEach, expect, it, vi } from "vitest";
import { flushSync, tick } from "svelte";
import FileQueue from "../../src/renderer/src/components/FileQueue.svelte";
import { AppController } from "../../src/renderer/src/lib/controller.svelte";
import { cleanup, render } from "./helpers";

afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(document, "getAnimations");
  Reflect.deleteProperty(document, "elementFromPoint");
  Reflect.deleteProperty(document.body, "setPointerCapture");
  Reflect.deleteProperty(document.body, "releasePointerCapture");
  Reflect.deleteProperty(window, "desktop");
});

function mockGeometry() {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      if (this.classList.contains("file-card")) {
        const y = (Number(this.getAttribute("aria-posinset")) - 1) * 80;
        return DOMRect.fromRect({ x: 0, y, width: 300, height: 70 });
      }
      return DOMRect.fromRect({ x: 0, y: 0, width: 900, height: 800 });
    },
  );
}

it("starts and cancels a keyboard drag without altering the queue", async () => {
  Object.defineProperty(document, "getAnimations", {
    configurable: true,
    value: () => [],
  });
  Object.defineProperty(window, "desktop", {
    configurable: true,
    value: { getThumbnail: vi.fn().mockResolvedValue(null) },
  });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ["a", "b"].map((id) => ({
    id,
    name: `${id}.png`,
    path: `C:\\${id}.png`,
    directory: "C:\\",
    extension: ".png",
    size: 10,
  }));
  const root = render(FileQueue, { model });
  const handle = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reorder a.png"]',
  )!;
  const start = new KeyboardEvent("keydown", {
    key: " ",
    bubbles: true,
    cancelable: true,
  });
  flushSync(() => handle.dispatchEvent(start));
  await tick();
  expect(start.defaultPrevented).toBe(true);
  const cancel = new KeyboardEvent("keydown", {
    key: "Escape",
    bubbles: true,
    cancelable: true,
  });
  flushSync(() => document.dispatchEvent(cancel));
  await tick();
  expect(cancel.defaultPrevented).toBe(true);
  expect(model.files.map((file) => file.id)).toEqual(["a", "b"]);
});

it("reorders the queue using the keyboard sensor", async () => {
  Object.defineProperty(document, "getAnimations", {
    configurable: true,
    value: () => [],
  });
  Object.defineProperty(window, "desktop", {
    configurable: true,
    value: { getThumbnail: vi.fn().mockResolvedValue(null) },
  });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ["a", "b", "c"].map((id) => ({
    id,
    name: `${id}.png`,
    path: `C:\\${id}.png`,
    directory: "C:\\",
    extension: ".png",
    size: 10,
  }));
  const root = render(FileQueue, { model });
  const handle = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reorder a.png"]',
  )!;
  handle.focus();
  handle.dispatchEvent(
    new KeyboardEvent("keydown", { key: " ", bubbles: true, cancelable: true }),
  );
  await new Promise((resolve) => setTimeout(resolve, 50));
  for (let i = 0; i < 9; i++) {
    document.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "ArrowDown",
        bubbles: true,
        cancelable: true,
      }),
    );
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  document.dispatchEvent(
    new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
    }),
  );
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(model.files.map((file) => file.id)).toEqual(["b", "a", "c"]);
});

it("activates, moves, and cancels a pointer drag without losing queue entries", async () => {
  Object.defineProperty(document, "getAnimations", {
    configurable: true,
    value: () => [],
  });
  Object.defineProperty(window, "desktop", {
    configurable: true,
    value: { getThumbnail: vi.fn().mockResolvedValue(null) },
  });
  Object.defineProperty(document.body, "setPointerCapture", {
    configurable: true,
    value: () => {},
  });
  Object.defineProperty(document.body, "releasePointerCapture", {
    configurable: true,
    value: () => {},
  });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ["a", "b", "c"].map((id) => ({
    id,
    name: `${id}.png`,
    path: `C:\\${id}.png`,
    directory: "C:\\",
    extension: ".png",
    size: 10,
  }));
  const root = render(FileQueue, { model });
  const handle = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reorder a.png"]',
  )!;
  const pointer = (type: string, y: number) =>
    new PointerEvent(type, {
      bubbles: true,
      cancelable: true,
      pointerId: 1,
      pointerType: "mouse",
      isPrimary: true,
      button: 0,
      clientX: 40,
      clientY: y,
    });
  const hitTest = vi.fn((_x: number, y: number) =>
    root.querySelector(`.file-card[aria-posinset="${Math.floor(y / 80) + 1}"]`),
  );
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: hitTest,
  });
  const down = pointer("pointerdown", 35);
  expect(down.isPrimary).toBe(true);
  handle.dispatchEvent(down);
  expect(down.defaultPrevented).toBe(true);
  document.dispatchEvent(pointer("pointermove", 48));
  await new Promise((resolve) => setTimeout(resolve, 50));
  for (let y = 55; y <= 130; y += 5) {
    const moving = pointer("pointermove", y);
    document.dispatchEvent(moving);
    expect(moving.defaultPrevented).toBe(true);
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  document.dispatchEvent(pointer("pointercancel", 130));
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(hitTest).toHaveBeenCalled();
  expect(model.files.map((file) => file.id)).toEqual(["a", "b", "c"]);
});