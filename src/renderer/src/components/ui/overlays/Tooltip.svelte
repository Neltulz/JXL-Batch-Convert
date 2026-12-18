<script lang="ts">
  import { onDestroy, type Snippet } from 'svelte';
  import { dismissLayer } from '../behaviors/dismiss';
  import { nativePopover } from '../behaviors/native-popover';
  import { createHoverDelay } from '../../menu/hover-delay';
  const generatedId = $props.id();
  let {
    text,
    children,
    delay = 300,
    id = generatedId
  }: { text: string; children: Snippet; delay?: number; id?: string } = $props();
  let host = $state<HTMLSpanElement>();
  let open = $state(false);
  let described: HTMLElement | null = null;
  let original: string | null = null;
  let timer = createHoverDelay();
  $effect(() => {
    timer.cancel();
    timer = createHoverDelay(delay);
    return () => timer.cancel();
  });
  function show(target?: HTMLElement): void {
    const element =
      target ?? host?.querySelector<HTMLElement>('button, a, input, select, textarea, [tabindex]');
    if (element && !element.matches(':disabled') && described !== element) {
      described = element;
      original = element.getAttribute('aria-describedby');
      element.setAttribute('aria-describedby', [original, id].filter(Boolean).join(' '));
    }
    open = true;
  }
  function hide(): void {
    timer.cancel();
    open = false;
    if (described) {
      if (original === null) described.removeAttribute('aria-describedby');
      else described.setAttribute('aria-describedby', original);
      described = null;
    }
  }
  onDestroy(hide);
</script>

<span
  bind:this={host}
  role="group"
  class="tooltip-host"
  use:dismissLayer={{ enabled: open, ondismiss: hide }}
  onpointerenter={() => timer.schedule(id, () => show())}
  onpointerleave={hide}
  onfocusin={(event) => show(event.target as HTMLElement)}
  onfocusout={hide}
>
  {@render children()}
  {#if host}<span
      {id}
      popover="manual"
      role="tooltip"
      class="tooltip"
      use:nativePopover={{
        open,
        anchor: host,
        onchange: (next) => {
          open = next;
        }
      }}
    >
      {text}
    </span>{/if}
</span>

<style>
  .tooltip-host {
    display: inline-flex;
  }
  .tooltip {
    position: fixed;
    inset: auto;
    margin: 0;
    max-width: min(300px, calc(100vw - 16px));
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    color: var(--text);
    font-size: calc(12px * var(--text-scale, 1));
    line-height: 1.5;
    box-shadow: 0 6px 20px #0005;
    pointer-events: none;
  }
</style>
