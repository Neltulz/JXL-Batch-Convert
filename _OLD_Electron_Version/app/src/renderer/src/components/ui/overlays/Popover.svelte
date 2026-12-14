<script lang="ts">
  import type { Snippet } from 'svelte';
  import Button from '../controls/Button.svelte';
  import { nativePopover } from '../behaviors/native-popover';
  import { dismissLayer } from '../behaviors/dismiss';
  import { restoreFocus } from '../behaviors/focus';
  const generatedId = $props.id();
  let {
    label,
    open = $bindable(false),
    children,
    id = generatedId
  }: { label: string; open?: boolean; children: Snippet; id?: string } = $props();
  let trigger = $state<HTMLButtonElement>();
  function close(restore: boolean): void {
    open = false;
    if (restore) restoreFocus(trigger);
  }
</script>

<div
  class="popover-host"
  use:dismissLayer={{ enabled: open, ondismiss: (reason) => close(reason === 'escape') }}
>
  <Button
    bind:element={trigger}
    aria-expanded={open}
    aria-controls={id}
    onclick={() => {
      open = !open;
    }}
  >
    {label}
  </Button>
  {#if trigger}<div
      {id}
      popover="manual"
      role="region"
      aria-label={label}
      class="popover"
      use:nativePopover={{
        open,
        anchor: trigger,
        onchange: (next) => {
          open = next;
        }
      }}
    >
      {@render children()}
    </div>{/if}
</div>

<style>
  .popover-host {
    display: inline-block;
  }
  .popover {
    position: fixed;
    inset: auto;
    margin: 0;
    max-width: min(360px, calc(100vw - 16px));
    padding: 16px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--panel);
    color: var(--text);
    box-shadow: 0 12px 32px #0005;
  }
</style>
