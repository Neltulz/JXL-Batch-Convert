import { afterEach, expect, it, vi } from 'vitest';
import { animateDragCollection } from '../../src/renderer/src/components/files/animate-drag-collection';

afterEach(() => { document.body.innerHTML = ''; vi.restoreAllMocks(); });

it('animates visible selected copies toward the moving preview and removes them on cancel', () => {
  const list = document.createElement('ul');
  document.body.append(list);
  for (let i = 0; i < 3; i++) {
    const card = document.createElement('li');
    card.className = 'file-card';
    card.setAttribute('aria-posinset', String(i + 1));
    card.innerHTML = `<button id="file-${i}">File</button>`;
    card.getBoundingClientRect = () => DOMRect.fromRect({ x: 10, y: 10 + i * 80, width: 300, height: 70 });
    list.append(card);
  }
  const setKeyframes = vi.fn();
  const cancel = vi.fn();
  const animation = { finished: new Promise<void>(() => {}), playState: 'running', effect: { setKeyframes }, cancel } as unknown as Animation;
  const descriptor = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'animate');
  Object.defineProperty(HTMLElement.prototype, 'animate', { configurable: true, value: vi.fn(() => animation) });
  try {
    const collection = animateDragCollection(list, 'a', [{ id: 'a' }, { id: 'b' }, { id: 'c' }], ['a', 'c']);
    const copies = document.querySelectorAll('.drag-collection-copy');
    expect(copies).toHaveLength(2);
    expect([...copies].every((copy) => copy.hasAttribute('inert') && copy.getAttribute('aria-hidden') === 'true')).toBe(true);
    expect([...copies].every((copy) => !copy.querySelector('[id]'))).toBe(true);
    collection.move(30, 40);
    expect(setKeyframes).toHaveBeenCalledTimes(2);
    expect(JSON.stringify(setKeyframes.mock.calls)).toContain('scale(0.22)');
    collection.stop();
    expect(cancel).toHaveBeenCalledTimes(2);
    expect(document.querySelectorAll('.drag-collection-copy')).toHaveLength(0);
    expect(list.querySelectorAll('.file-card')).toHaveLength(3);
  } finally {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, 'animate', descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, 'animate');
  }
});

it('does not create animations when reduced motion is enabled', () => {
  vi.spyOn(window, 'matchMedia').mockReturnValue({ matches: true } as MediaQueryList);
  const list = document.createElement('ul');
  document.body.append(list);
  const animation = animateDragCollection(list, 'a', [{ id: 'a' }], ['a']);
  animation.move(10, 10);
  animation.stop();
  expect(document.querySelector('.drag-collection-copy')).toBeNull();
});
