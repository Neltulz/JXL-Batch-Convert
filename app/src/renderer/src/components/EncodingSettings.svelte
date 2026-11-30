<script lang="ts">
  import type { Settings } from '../../../shared/types';
  import { applyPreset, defaultSettings } from '../../../shared/settings';
  const defaults = defaultSettings();
  import { Checkbox, NumberInput, Select } from './ui/controls';
  import { Field, Panel } from './ui/layout';
  let {
    settings,
    disabled,
    onchange
  }: { settings: Settings; disabled: boolean; onchange: (settings: Settings) => void } = $props();
  function update(patch: Partial<Settings>): void {
    onchange({ ...settings, ...patch, preset: 'custom' });
  }
  function updateNumber(
    key: 'distance' | 'effort' | 'maxJobs' | 'noiseIso',
    input: HTMLInputElement
  ): void {
    if (input.validity.valid && Number.isFinite(input.valueAsNumber))
      update({ [key]: input.valueAsNumber });
  }
</script>

<Panel heading="Encoding" bodyPadding="0 18px 18px">
  {#snippet actions()}
    <label class="preset">
      Preset <Select
        {disabled}
        value={settings.preset}
        onchange={(event) =>
          onchange(applyPreset(settings, event.currentTarget.value as Settings['preset']))}
      >
        <option value="default">Default · d1.0 / e7</option>
        <option value="middle">Middle Road · d1.5 / e5</option>
        <option value="screenshot">Screenshot · lossless</option>
        <option value="lossless">Lossless</option>
        <option value="near-lossless">Near lossless · d0.1</option>
        <option value="custom">Custom</option>
      </Select>
    </label>
  {/snippet}
  <fieldset {disabled}>
    <label>
      Encoding mode <Select
        value={settings.mathMode}
        onchange={(event) =>
          update({ mathMode: event.currentTarget.value as Settings['mathMode'], noise: false })}
      >
        <option value="vardct">VarDCT</option><option value="modular">Modular</option>
      </Select>
    </label>
    <div class="fields">
      <Field label="Output bit depth">
        {#snippet children(attributes)}<Select
            {...attributes}
            value={String(settings.outputBitDepth)}
            onchange={(event) =>
              onchange({
                ...settings,
                outputBitDepth:
                  event.currentTarget.value === 'auto'
                    ? 'auto'
                    : (Number(event.currentTarget.value) as 8 | 10 | 12 | 16)
              })}
          >
            <option value="auto">Auto (preserve precision)</option>
            <option value="8">8-bit</option>
            <option value="10">10-bit</option>
            <option value="12">12-bit</option>
            <option value="16">16-bit</option>
          </Select>{/snippet}
      </Field>
      <Field label="Distance">
        {#snippet children(attributes)}<NumberInput
            {...attributes}
            min={0}
            max={25}
            step={0.1}
            value={settings.distance}
            required
            resetValue={defaults.distance}
            onchange={(event) => updateNumber('distance', event.currentTarget)}
          />{/snippet}
      </Field>
      <Field label="Effort">
        {#snippet children(attributes)}<NumberInput
            {...attributes}
            min={1}
            max={10}
            value={settings.effort}
            required
            resetValue={defaults.effort}
            onchange={(event) => updateNumber('effort', event.currentTarget)}
          />{/snippet}
      </Field>
      <Field label="Parallel jobs">
        {#snippet children(attributes)}<NumberInput
            {...attributes}
            min={1}
            max={32}
            value={settings.maxJobs}
            required
            resetValue={defaults.maxJobs}
            onchange={(event) => updateNumber('maxJobs', event.currentTarget)}
          />{/snippet}
      </Field>
    </div>
    <p class="hint">
      Distance 0 preserves decoded pixels at the selected output precision. Higher values allow more
      loss. Supported HDR is retained with every preset. Use fewer parallel jobs for large images.
    </p>
    <p class="hint">
      Auto preserves decoded precision (including 16-bit output for AVIF). Lowering bit depth can
      introduce banding even with Lossless; increasing it cannot restore detail. Bit depth does not
      convert HDR to SDR. Explicit choices re-encode JPEG pixels and disable lossless JPEG fallback.
      Alpha transparency retains its decoded precision.
    </p>
    <div class="checks">
      <Checkbox
        label="Re-encode JPEG pixels (instead of lossless JPEG transcoding)"
        disabled={settings.outputBitDepth !== 'auto'}
        checked={settings.forceVardct || settings.outputBitDepth !== 'auto'}
        oncheckedchange={(forceVardct) => update({ forceVardct })}
      />
      <div class="indent">
        <Checkbox
          label="Retry larger JPEG outputs with lossless transcoding"
          disabled={settings.outputBitDepth !== 'auto' ||
            !settings.forceVardct ||
            settings.distance === 0}
          checked={settings.jpegFallback}
          oncheckedchange={(jpegFallback) => update({ jpegFallback })}
        />
      </div>
      <Checkbox
        label="Progressive rendering"
        checked={settings.progressive}
        oncheckedchange={(progressive) => update({ progressive })}
      />
      <div class="noise">
        <Checkbox
          label="Photon noise synthesis"
          disabled={settings.mathMode === 'modular' || settings.distance === 0}
          checked={settings.noise}
          oncheckedchange={(noise) => update({ noise })}
        />
        <label class="iso">
          ISO <NumberInput
            min={0}
            max={100000}
            disabled={!settings.noise}
            value={settings.noiseIso}
            required
            resetValue={defaults.noiseIso}
            onchange={(event) => updateNumber('noiseIso', event.currentTarget)}
          />
        </label>
      </div>
    </div>
  </fieldset>
</Panel>

<style>
  fieldset {
    padding: 0;
  }
  .preset {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: 12px;
  }
  .fields {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 180px), 1fr));
    gap: 18px;
    margin-top: 16px;
  }
  .checks {
    display: grid;
  }
  .indent {
    margin-left: 22px;
  }
  .noise {
    display: flex;
    flex-wrap: wrap;
    gap: 24px;
    align-items: center;
  }
  .iso {
    display: flex;
    gap: 6px;
    align-items: center;
    width: 230px;
  }
</style>
