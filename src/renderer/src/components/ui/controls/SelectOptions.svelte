<script lang="ts">
  import type { SelectChoice } from './select-source';
  let {
    choices,
    active,
    value,
    id,
    onchoose,
    onhover
  }: {
    choices: SelectChoice[];
    active: number;
    value: string;
    id: string;
    onchoose: (index: number) => void;
    onhover: (index: number) => void;
  } = $props();
</script>

{#each choices as choice, index (index)}
  {#if choice.group && (index === 0 || choices[index - 1].group !== choice.group)}
    <div class="group-label" aria-hidden="true">{choice.group}</div>
  {/if}
  <button
    type="button"
    role="option"
    id={`${id}-${index}`}
    tabindex="-1"
    aria-selected={choice.value === value}
    aria-label={choice.warning ? `${choice.group ? `${choice.group}: ` : ''}${choice.label} (warning)` : choice.group ? `${choice.group}: ${choice.label}` : undefined}
    disabled={choice.disabled}
    class:active={active === index}
    class:selected={choice.value === value}
    onpointerdown={(event) => event.preventDefault()}
    onpointermove={() => onhover(index)}
    onclick={() => onchoose(index)}
  >
    <span class="check" aria-hidden="true">
      {#if choice.value === value}<svg viewBox="0 0 16 16"><path d="m3 8 3 3 7-7" /></svg>{/if}
    </span><span class="label">{choice.label}{#if choice.warning}<span class="warning" aria-hidden="true"> ⚠</span>{/if}</span>
  </button>
{:else}<div class="empty">No options available</div>{/each}

<style>
  button {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    min-height: 36px;
    padding: 9px 14px 9px 10px;
    border: 0;
    border-left: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  button.active:enabled,
  button:hover:enabled {
    background: var(--control-hover);
  }
  button.selected {
    color: var(--accent-secondary);
    border-left-color: var(--accent-secondary);
    font-weight: 600;
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .check {
    display: inline-flex;
    width: 16px;
    height: 16px;
    flex-shrink: 0;
  }
  svg {
    width: 16px;
    height: 16px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .warning {
    color: #e6ad3c;
    font-size: 11px;
  }
  .group-label {
    padding: 10px 14px 5px;
    color: var(--muted);
    font-size: 11px;
    font-weight: 650;
    letter-spacing: 0.04em;
  }
  .empty {
    padding: 12px 16px;
    color: var(--muted);
  }
</style>
