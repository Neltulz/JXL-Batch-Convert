<script lang="ts">
  import type { Snippet } from 'svelte';
  const generatedId = $props.id();
  let {
    label,
    hint,
    error,
    id = generatedId,
    children
  }: {
    label: string;
    hint?: string;
    error?: string;
    id?: string;
    children: Snippet<
      [{ id: string; 'aria-describedby': string | undefined; 'aria-invalid': boolean | undefined }]
    >;
  } = $props();
</script>

<div class="field">
  <label for={id}>{label}</label>
  {@render children({
    id,
    'aria-describedby': error ? `${id}-error` : hint ? `${id}-hint` : undefined,
    'aria-invalid': error ? true : undefined
  })}
  {#if error}<span id={`${id}-error`} class="error" role="alert">{error}</span>{:else if hint}<span
      id={`${id}-hint`}
      class="hint"
    >
      {hint}
    </span>{/if}
</div>

<style>
  .field {
    display: grid;
    align-content: start;
    gap: 6px;
    min-width: 0;
  }
  label {
    color: var(--text);
    font-size: 12px;
  }
  .hint,
  .error {
    font-size: 12px;
    line-height: 1.5;
    margin: 0;
  }
  .hint {
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
</style>
