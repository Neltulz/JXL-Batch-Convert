<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { Theme } from '../../../shared/types';
  import Dialog from './ui/overlays/Dialog.svelte';
  import Button from './ui/controls/Button.svelte';
  import SegmentedControl from './ui/controls/SegmentedControl.svelte';
  import SliderField from './ui/controls/SliderField.svelte';
  import Switch from './ui/controls/Switch.svelte';

  let { model, onclose }: { model: AppController; onclose: () => void } = $props();
  let dialog = $state<HTMLDialogElement>();
  const themes = [{ value: 'dark', label: 'Dark' }, { value: 'light', label: 'Light' }, { value: 'system', label: 'System' }];
  const densities = [{ value: 'compact', label: 'Compact' }, { value: 'comfortable', label: 'Comfortable' }, { value: 'spacious', label: 'Spacious' }];
</script>

<Dialog open title="Settings" bind:element={dialog} {onclose}>
  <section aria-labelledby="appearance-heading">
    <h3 id="appearance-heading">Appearance</h3>
    <div class="settings">
      <div class="appearance-card">
      <SegmentedControl label="Theme" value={model.settings.theme} options={themes}
        onchange={(theme) => model.updateSettings({ ...model.settings, theme: theme as Theme })} />
      <SegmentedControl label="Spacing" value={model.settings.density} options={densities}
        onchange={(density) => model.updateSettings({ ...model.settings, density: density as 'compact' | 'comfortable' | 'spacious' })} />
      </div>
      <div class="appearance-card scale-card">
      <SliderField horizontal label="App zoom (%)" value={model.settings.zoomPercent} min={50} max={200} step={1} resetValue={100} showLabelReset
        help={{ heading: 'App zoom', text: 'Scales the entire interface, including text, controls and images.', footer: 'Default: 100%.', tone: 'neutral' }}
        onvaluechange={(value) => model.setZoom(value)} />
      <SliderField horizontal label="Text size (%)" value={model.settings.fontScalePercent} min={100} max={130} step={5} resetValue={100} showLabelReset
        help={{ heading: 'Text size', text: 'Scales text independently of the rest of the interface.', footer: 'Default: 100%.', tone: 'neutral' }}
        onvaluechange={(fontScalePercent) => model.updateSettings({ ...model.settings, fontScalePercent })} />
      </div>
      <div class="motion-row">
      <Switch label="Reduce motion" checked={model.settings.reduceMotion}
        oncheckedchange={(reduceMotion) => model.updateSettings({ ...model.settings, reduceMotion })} />
      </div>
    </div>
  </section>
  {#snippet footer()}<Button onclick={() => dialog?.close()}>Close</Button>{/snippet}
</Dialog>

<style>
  h3 { margin: 0 0 12px; font-size: calc(12px * var(--text-scale, 1)); letter-spacing: .01em; }
  .settings { display: grid; gap: 10px; }
  .appearance-card, .motion-row {
    border: 1px solid var(--border);
    border-radius: 10px;
    background: color-mix(in srgb, var(--bg) 45%, var(--panel));
    padding: 14px;
  }
  .appearance-card { display: grid; gap: 16px; }
  .scale-card { gap: 12px; }
  .motion-row { display: flex; align-items: center; min-height: 48px; }
</style>
