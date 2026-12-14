<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Switch as BitsSwitch } from 'bits-ui';
  let {
    label,
    id,
    labelHidden = false,
    stateText,
    textPosition = 'left',
    checked = false,
    disabled = false,
    oncheckedchange
  }: {
    label: string;
    id?: string;
    labelHidden?: boolean;
    stateText?: Snippet<[{ checked: boolean }]>;
    textPosition?: 'left' | 'right';
    checked?: boolean;
    disabled?: boolean;
    oncheckedchange: (value: boolean) => void;
  } = $props();
</script>

<label class="switch" class:checked class:disabled>
  {#if stateText && textPosition === 'left'}<span class="state-text" aria-hidden="true">
      {@render stateText({ checked })}
    </span>{/if}
  <BitsSwitch.Root {id} {checked} {disabled} onCheckedChange={oncheckedchange} aria-label={label} class="track">
    <span class="thumb" aria-hidden="true"></span>
  </BitsSwitch.Root>
  {#if stateText && textPosition === 'right'}<span class="state-text" aria-hidden="true">
      {@render stateText({ checked })}
    </span>{/if}
  <span class:visually-hidden={labelHidden}>{label}</span>
</label>

<style>
  .switch {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
    border: 0;
  }
  .switch :global(.track) {
    width: 32px;
    height: 18px;
    flex-shrink: 0;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg);
    display: flex;
    align-items: center;
    padding: 2px;
    box-sizing: border-box;
  }
  .thumb {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--muted);
    transition: transform 120ms;
  }
  .checked :global(.track) {
    background: var(--accent-secondary);
    border-color: var(--accent-secondary);
  }
  .checked .thumb {
    background: #071019;
    transform: translateX(14px);
  }
  .switch :global(.track:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .switch.disabled {
    opacity: 0.5;
    cursor: default;
  }
  @media (prefers-reduced-motion: reduce) {
    .thumb {
      transition: none;
    }
  }
</style>
