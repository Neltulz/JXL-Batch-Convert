// One shared surface avoids mounting and measuring a popup for every trigger.
let surface: HTMLDivElement | undefined;
let owner: HTMLElement | undefined;
let pending: HTMLElement | undefined;
let pendingContent: TooltipContent | undefined;
let dismissing = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let frame = 0;
let revealFrame = 0;
let cursor: { x: number; y: number } | undefined;
let size = { width: 0, height: 0 };
const id = 'shared-no-lag-tooltip';
export type TooltipContent =
  | string
  | {
      heading?: string;
      text?: string;
      rows?: { label: string; value: string }[];
      image?: { src: string; width: number; height: number };
      footer?: string;
      tone?: 'positive' | 'warning' | 'neutral';
    };

function removeDescription(element: HTMLElement | undefined): void {
  if (!element) return;
  const remaining = (element.getAttribute('aria-describedby') ?? '')
    .split(/\s+/)
    .filter((part) => part && part !== id);
  if (remaining.length) element.setAttribute('aria-describedby', remaining.join(' '));
  else element.removeAttribute('aria-describedby');
}

function cancelTimer(): void {
  if (timer) clearTimeout(timer);
  timer = undefined;
}
function position(): void {
  frame = 0;
  if (!surface || (!owner && !cursor)) return;
  const anchor =
    cursor ??
    (() => {
      const rect = owner!.getBoundingClientRect();
      return { x: rect.left, y: rect.bottom };
    })();
  const x = Math.max(8, Math.min(anchor.x + 12, window.innerWidth - size.width - 8));
  let y = anchor.y + 16;
  if (y + size.height > window.innerHeight - 8) y = anchor.y - size.height - 12;
  y = Math.max(8, Math.min(y, window.innerHeight - size.height - 8));
  surface.style.transform = `translate(${Math.round(x)}px, ${Math.round(y)}px)`;
}
function schedulePosition(): void {
  if (!frame) frame = requestAnimationFrame(position);
}
function trackFadingTooltip(event: PointerEvent): void {
  cursor = { x: event.clientX, y: event.clientY };
  schedulePosition();
}
function stopFadeTracking(): void {
  document.removeEventListener('pointermove', trackFadingTooltip);
}
export function hideTooltip(trigger?: HTMLElement, immediate = false): void {
  if (trigger && owner !== trigger && pending !== trigger) return;
  dismissing = true;
  cancelTimer();
  pending = undefined;
  pendingContent = undefined;
  // Keep following the pointer during the dismissal delay as well as the fade.
  if (owner && cursor && surface?.matches(':popover-open'))
    document.addEventListener('pointermove', trackFadingTooltip);
  const hide = (): void => {
    if (trigger && owner !== trigger) return;
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    if (revealFrame) cancelAnimationFrame(revealFrame);
    revealFrame = 0;
    removeDescription(owner);
    owner = undefined;
    if (surface?.matches(':popover-open')) {
      surface.dataset.visible = 'false';
      const duration = (document.documentElement.dataset.reduceMotion === 'true' || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) ? 0 : 120;
      if (duration === 0) {
        stopFadeTracking();
        cursor = undefined;
        surface.hidePopover();
      } else {
        if (cursor) document.addEventListener('pointermove', trackFadingTooltip);
        timer = setTimeout(() => {
          timer = undefined;
          stopFadeTracking();
          cursor = undefined;
          if (frame) cancelAnimationFrame(frame);
          frame = 0;
          if (!owner && surface?.matches(':popover-open')) surface.hidePopover();
        }, duration);
      }
    }
  };
  if (immediate) hide();
  else timer = setTimeout(hide, 80);
}
export function showTooltip(
  trigger: HTMLElement,
  content: TooltipContent,
  point?: { x: number; y: number }
): void {
  dismissing = false;
  cancelTimer();
  stopFadeTracking();
  pending = trigger;
  pendingContent = content;
  cursor = point;
  const handoff = !!owner || !!surface?.matches(':popover-open');
  const show = (): void => {
    if (!surface) {
      surface = document.createElement('div');
      surface.id = id;
      surface.setAttribute('role', 'tooltip');
      surface.setAttribute('popover', 'manual');
      surface.className = 'no-lag-tooltip-surface';
    }
    if (!surface.isConnected) document.body.append(surface);
    if (owner !== trigger) removeDescription(owner);
    owner = trigger;
    pending = undefined;
    const current = pendingContent ?? content;
    pendingContent = undefined;
    const detail = typeof current === 'string' ? { text: current } : current;
    surface.replaceChildren();
    const layout = document.createElement('div');
    layout.className = 'no-lag-tooltip-layout';
    if (detail.image) {
      const image = document.createElement('img');
      image.className = 'no-lag-tooltip-image';
      image.src = detail.image.src;
      image.alt = '';
      image.width = detail.image.width;
      image.height = detail.image.height;
      image.addEventListener('error', () => image.remove(), { once: true });
      layout.append(image);
    }
    const information = document.createElement('div');
    information.className = 'no-lag-tooltip-information';
    layout.append(information);
    surface.append(layout);
    if (detail.heading) {
      const heading = document.createElement('strong');
      heading.className = 'no-lag-tooltip-heading';
      heading.textContent = detail.heading;
      information.append(heading);
    }
    if (detail.text) {
      const body = document.createElement('div');
      body.className = 'no-lag-tooltip-body';
      body.textContent = detail.text;
      information.append(body);
    }
    if (detail.rows?.length) {
      const rows = document.createElement('dl');
      rows.className = 'no-lag-tooltip-rows';
      for (const row of detail.rows) {
        const label = document.createElement('dt');
        label.textContent = row.label;
        const value = document.createElement('dd');
        value.textContent = row.value;
        rows.append(label, value);
      }
      information.append(rows);
    }
    if (detail.footer) {
      const footer = document.createElement('div');
      footer.className = `no-lag-tooltip-footer ${detail.tone ?? 'neutral'}`;
      footer.textContent = detail.footer;
      surface.append(footer);
    }
    const descriptions = (trigger.getAttribute('aria-describedby') ?? '')
      .split(/\s+/)
      .filter(Boolean);
    if (!descriptions.includes(id))
      trigger.setAttribute('aria-describedby', [...descriptions, id].join(' '));
    const alreadyOpen = surface.matches(':popover-open');
    if (!alreadyOpen) {
      surface.dataset.visible = 'false';
      surface.showPopover();
    }
    const rect = surface.getBoundingClientRect();
    size = { width: rect.width, height: rect.height };
    position();
    if (revealFrame) cancelAnimationFrame(revealFrame);
    if (alreadyOpen) surface.dataset.visible = 'true';
    else
      revealFrame = requestAnimationFrame(() => {
        revealFrame = 0;
        if (owner === trigger && surface) surface.dataset.visible = 'true';
      });
  };
  if (!point || handoff) show();
  else timer = setTimeout(show, 120);
}

/** Attach the shared, cursor-following tooltip to any existing element. */
export function noLagTooltip(node: HTMLElement, initial: TooltipContent | undefined) {
  let content = initial;
  let pointerFocused = false;
  const pointerDown = (): void => {
    pointerFocused = true;
  };
  const enter = (event: PointerEvent): void => {
    if (content && event.pointerType !== 'touch')
      showTooltip(node, content, { x: event.clientX, y: event.clientY });
  };
  const move = (event: PointerEvent): void =>
    moveTooltip(node, { x: event.clientX, y: event.clientY });
  const leave = (): void => {
    if (document.activeElement !== node || pointerFocused) hideTooltip(node);
  };
  const focus = (): void => {
    if (content) showTooltip(node, content);
  };
  const blur = (): void => {
    pointerFocused = false;
    hideTooltip(node, true);
  };
  const key = (event: KeyboardEvent): void => {
    pointerFocused = false;
    if (event.key === 'Escape') hideTooltip(node, true);
  };
  node.addEventListener('pointerenter', enter);
  node.addEventListener('pointerdown', pointerDown);
  node.addEventListener('pointermove', move);
  node.addEventListener('pointerleave', leave);
  node.addEventListener('focus', focus);
  node.addEventListener('blur', blur);
  node.addEventListener('keydown', key);
  return {
    update(next: TooltipContent | undefined) {
      content = next;
      if (!content) hideTooltip(node, true);
      // Async details can arrive while the pointer is still over this trigger.
      // Keep its position and open state, without restarting the hover delay.
      else if (owner === node && !dismissing) showTooltip(node, content, cursor);
      else if (pending === node) pendingContent = content;
    },
    destroy() {
      hideTooltip(node, true);
      node.removeEventListener('pointerenter', enter);
      node.removeEventListener('pointerdown', pointerDown);
      node.removeEventListener('pointermove', move);
      node.removeEventListener('pointerleave', leave);
      node.removeEventListener('focus', focus);
      node.removeEventListener('blur', blur);
      node.removeEventListener('keydown', key);
    }
  };
}
export function moveTooltip(trigger: HTMLElement, point: { x: number; y: number }): void {
  if (owner !== trigger && pending !== trigger) return;
  cursor = point;
  if (owner === trigger) schedulePosition();
}
