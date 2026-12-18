<script lang="ts">
  let { label, value, options, onchange }: {
    label: string;
    value: string;
    options: { value: string; label: string }[];
    onchange: (value: string) => void;
  } = $props();
  const name = $props.id();
</script>

<fieldset class="segmented">
  <legend>{label}</legend>
  <div class="options">
    {#each options as option (option.value)}
      <label class:active={value === option.value}>
        <input type="radio" {name} value={option.value} checked={value === option.value}
          onchange={() => onchange(option.value)} />
        <span>{option.label}</span>
      </label>
    {/each}
  </div>
</fieldset>

<style>
  .segmented { border: 0; padding: 0; margin: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 8px; font-size: calc(12px * var(--text-scale, 1)); font-weight: 600; }
  .options { display: flex; border: 1px solid var(--border); border-radius: 7px; overflow: hidden; }
  label { flex: 1; min-width: 0; position: relative; text-align: center; cursor: pointer; }
  label + label { border-left: 1px solid var(--border); }
  label.active { color: var(--text); background: color-mix(in srgb, var(--accent) 22%, var(--panel)); }
  label:hover { background: color-mix(in srgb, var(--accent) 12%, var(--panel)); }
  label.active:hover { background: color-mix(in srgb, var(--accent) 26%, var(--panel)); }
  input { position: absolute; opacity: 0; inset: 0; width: 100%; height: 100%; margin: 0; cursor: pointer; }
  label:has(input:focus-visible) { outline: 2px solid var(--accent); outline-offset: -2px; }
  span { display: block; padding: 8px 10px; font-size: calc(12px * var(--text-scale, 1)); }
</style>
