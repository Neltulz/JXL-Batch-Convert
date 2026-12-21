import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { flushSync, tick } from "svelte";
import FileQueue from "../../src/renderer/src/components/FileQueue.svelte";
import { AppController } from "../../src/renderer/src/lib/controller.svelte";
import { cleanup, clickDialogButton, installPopoverStub, render } from "./helpers";

let restorePopover: () => void;
beforeEach(() => {
  restorePopover = installPopoverStub();
});

afterEach(async () => {
  await cleanup();
  restorePopover();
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
      if (this.hasAttribute('data-dnd-overlay')) {
        return DOMRect.fromRect({ x: 0, y: parseFloat(this.style.getPropertyValue('--dnd-top')) || 0, width: 300, height: 70 });
      }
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
  const select = root.querySelector<HTMLButtonElement>(".file-select")!;
  const start = new KeyboardEvent("keydown", {
    key: " ",
    bubbles: true,
    cancelable: true,
  });
  flushSync(() => select.dispatchEvent(start));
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
  const select = root.querySelector<HTMLButtonElement>(".file-select")!;
  select.focus();
  select.dispatchEvent(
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

it('moves selected files together using keyboard drag', async () => {
  Object.defineProperty(document, 'getAnimations', { configurable: true, value: () => [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null) } });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ['a', 'b', 'c'].map((id) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 10 }));
  model.selectFile('a');
  model.selectFile('c', { ctrlKey: true, metaKey: false, shiftKey: false });
  const root = render(FileQueue, { model });
  const select = root.querySelector<HTMLButtonElement>('.file-select')!;
  select.focus();
  select.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }));
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(new Set([...root.querySelectorAll('.group-dragging')].map((row) => row.getAttribute('aria-posinset')))).toEqual(new Set(['1', '3']));
  const preview = root.querySelector('[data-dnd-overlay] .drag-preview')!;
  expect(preview.textContent).toContain('Moving 2 files');
  expect(preview.textContent).toContain('a.png');
  expect(preview.textContent).toContain('c.png');
  for (let i = 0; i < 9; i++) {
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  await vi.waitFor(() => expect(root.querySelector('.file-card[data-drop-side="after"]')).not.toBeNull());
  expect(model.files.map((file) => file.id)).toEqual(['a', 'b', 'c']);
  flushSync(() => { model.files = model.files.map((file) => file.id === 'b' ? { ...file, name: 'updated.png' } : file); });
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
  await new Promise((resolve) => setTimeout(resolve, 50));
  await vi.waitFor(() => expect(model.files.map((file) => file.id)).toEqual(['b', 'a', 'c']));
  expect(model.files[0].name).toBe('updated.png');
  expect(model.selectedFileIds).toEqual(['a', 'c']);
  expect(root.querySelector('[data-dnd-overlay] .drag-preview')).toBeNull();
});

it('restores the original order after cancelling a moved group with the keyboard', async () => {
  Object.defineProperty(document, 'getAnimations', { configurable: true, value: () => [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null) } });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ['a', 'b', 'c'].map((id) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 10 }));
  model.selectFile('a');
  model.selectFile('c', { ctrlKey: true, metaKey: false, shiftKey: false });
  const root = render(FileQueue, { model });
  const select = root.querySelector<HTMLButtonElement>('.file-select')!;
  select.focus();
  select.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }));
  await new Promise((resolve) => setTimeout(resolve, 50));
  for (let i = 0; i < 9; i++) {
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  await vi.waitFor(() => expect(root.querySelector('.file-card[data-drop-side="after"]')).not.toBeNull());
  expect(model.files.map((file) => file.id)).toEqual(['a', 'b', 'c']);
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  await vi.waitFor(() => expect(model.files.map((file) => file.id)).toEqual(['a', 'b', 'c']));
  expect(model.selectedFileIds).toEqual(['a', 'c']);
});

it('marks a group drop before the first unselected file', async () => {
  Object.defineProperty(document, 'getAnimations', { configurable: true, value: () => [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null) } });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ['a', 'b', 'c'].map((id) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 10 }));
  model.selectFile('b');
  model.selectFile('c', { ctrlKey: true, metaKey: false, shiftKey: false });
  const root = render(FileQueue, { model });
  const select = root.querySelector<HTMLButtonElement>('.file-card[aria-posinset="2"] .file-select')!;
  select.focus();
  select.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }));
  await new Promise((resolve) => setTimeout(resolve, 50));
  for (let i = 0; i < 9; i++) {
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  await vi.waitFor(() => expect(root.querySelector('.file-card[aria-posinset="1"][data-drop-side="before"]')).not.toBeNull());
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
  await vi.waitFor(() => expect(model.files.map((file) => file.id)).toEqual(['b', 'c', 'a']));
});

it('preserves a selected group when a pointer drag is cancelled', async () => {
  Object.defineProperty(document, 'getAnimations', { configurable: true, value: () => [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null) } });
  Object.defineProperty(document.body, 'setPointerCapture', { configurable: true, value: () => {} });
  Object.defineProperty(document.body, 'releasePointerCapture', { configurable: true, value: () => {} });
  mockGeometry();
  const model = new AppController();
  model.ready = true;
  model.files = ['a', 'b', 'c'].map((id) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 10 }));
  model.selectFile('a');
  model.selectFile('c', { ctrlKey: true, metaKey: false, shiftKey: false });
  const root = render(FileQueue, { model });
  Object.defineProperty(document, 'elementFromPoint', { configurable: true, value: (_x: number, y: number) => root.querySelector(`.file-card[aria-posinset="${Math.floor(y / 80) + 1}"]`) });
  const pointer = (type: string, y: number) => new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0, clientX: 40, clientY: y });
  root.querySelector<HTMLElement>('.file-select')!.dispatchEvent(pointer('pointerdown', 35));
  await new Promise((resolve) => setTimeout(resolve, 175));
  document.dispatchEvent(pointer('pointermove', 48));
  await new Promise((resolve) => setTimeout(resolve, 50));
  const dragPreview = root.querySelector<HTMLElement>('[data-dnd-overlay] .drag-preview');
  expect(dragPreview).not.toBeNull();
  expect(parseFloat(dragPreview!.style.left)).toBeGreaterThan(0);
  expect(parseFloat(dragPreview!.style.top)).toBeGreaterThan(0);
  for (let y = 55; y <= 130; y += 5) {
    document.dispatchEvent(pointer('pointermove', y));
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  document.dispatchEvent(pointer('pointercancel', 130));
  await vi.waitFor(() => expect(model.files.map((file) => file.id)).toEqual(['a', 'b', 'c']));
  expect(model.selectedFileIds).toEqual(['a', 'c']);
});

it.each([
  [".file-card", true],
  [".thumbnail", true],
  [".filename", true],
  [".filename", false],
] as const)(
  "drags from %s (hold first: %s) and restores the queue on cancellation",
  async (selector, holdFirst) => {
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
    const target = root.querySelector<HTMLElement>(selector)!;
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
      root.querySelector(
        `.file-card[aria-posinset="${Math.floor(y / 80) + 1}"]`,
      ),
    );
    Object.defineProperty(document, "elementFromPoint", {
      configurable: true,
      value: hitTest,
    });
    const down = pointer("pointerdown", 35);
    expect(down.isPrimary).toBe(true);
    target.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(false);
    if (holdFirst) await new Promise((resolve) => setTimeout(resolve, 175));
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
  },
);
it('selects a row on a quick click without activating a drag', async () => {
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null) } });
  const model = new AppController();
  model.ready = true;
  model.files = [{ id: 'a', name: 'a.png', path: 'C:\\a.png', directory: 'C:\\', extension: '.png', size: 10 }];
  const root = render(FileQueue, { model });
  const select = root.querySelector<HTMLButtonElement>('.file-select')!;
  const down = new PointerEvent('pointerdown', { bubbles: true, cancelable: true, pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0 });
  const up = new PointerEvent('pointerup', { bubbles: true, cancelable: true, pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0 });
  select.dispatchEvent(down);
  select.dispatchEvent(up);
  flushSync(() => select.click());
  await new Promise((resolve) => setTimeout(resolve, 175));
  expect(model.selectedId).toBe('a');
  expect(down.defaultPrevented).toBe(false);
  expect(model.files.map((file) => file.id)).toEqual(['a']);
});
it('does not start dragging while the pointer is held still', async () => {
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null) } });
  const model = new AppController();
  model.ready = true;
  model.files = [{ id: 'a', name: 'a.png', path: 'C:\\a.png', directory: 'C:\\', extension: '.png', size: 10 }];
  const root = render(FileQueue, { model });
  const select = root.querySelector<HTMLButtonElement>('.file-select')!;
  select.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0, clientX: 40, clientY: 35 }));
  await new Promise((resolve) => setTimeout(resolve, 200));
  flushSync();
  expect(root.querySelector('.file-card.reordering')).toBeNull();
  document.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0, clientX: 40, clientY: 35 }));
});
it("reserves Enter for selection and keeps action buttons independent from dragging", async () => {
  Object.defineProperty(window, "desktop", {
    configurable: true,
    value: { getThumbnail: vi.fn().mockResolvedValue(null) },
  });
  const model = new AppController();
  model.ready = true;
  model.files = [
    {
      id: "a",
      name: "a.exr",
      path: "C:\\a.exr",
      directory: "C:\\",
      extension: ".exr",
      size: 10,
    },
  ];
  const review = vi
    .spyOn(model, "openSourceReview")
    .mockImplementation(() => {});
  const root = render(FileQueue, { model });
  const select = root.querySelector<HTMLButtonElement>(".file-select")!;
  expect(root.querySelector(".reorder-handle")).toBeNull();
  expect(select.getAttribute("aria-keyshortcuts")).toContain("Enter Space");
  expect(select.getAttribute("aria-keyshortcuts")).toContain("Control+A");
  expect(
    select.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "Enter",
        bubbles: true,
        cancelable: true,
      }),
    ),
  ).toBe(true);
  flushSync(() => select.click());
  expect(model.selectedId).toBe("a");
  for (const selector of ['[aria-label^="Review source"]', ".remove button"]) {
    const button = root.querySelector<HTMLButtonElement>(selector)!;
    const down = new PointerEvent("pointerdown", {
      bubbles: true,
      cancelable: true,
      isPrimary: true,
      pointerType: "mouse",
      button: 0,
    });
    button.dispatchEvent(down);
    expect(down).not.toHaveProperty("sensor");
    expect(
      button.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: " ",
          bubbles: true,
          cancelable: true,
        }),
      ),
    ).toBe(true);
    flushSync(() => button.click());
  }
  expect(review).toHaveBeenCalledWith("a");
  expect(model.files).toHaveLength(1);
  clickDialogButton(root, "Remove file");
  expect(model.files).toHaveLength(0);
});
