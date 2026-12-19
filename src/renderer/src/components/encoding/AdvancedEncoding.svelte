<script lang="ts">
  import type { Settings } from '../../../../shared/types';
  import { defaultSettings } from '../../../../shared/settings';
  import { settingsGroupReset } from '../../../../shared/settings-group-reset';
  import { Checkbox, NumberInput, Select } from '../ui/controls';
  import SliderField from '../ui/controls/SliderField.svelte';
  import ResetIcon from '../ui/controls/ResetIcon.svelte';
  import { ResponsiveField } from '../ui/layout';
  import SettingsGroup from '../ui/layout/SettingsGroup.svelte';
  import SettingsRow from '../ui/layout/SettingsRow.svelte';
  import NoLagTooltipTrigger from '../ui/overlays/NoLagTooltipTrigger.svelte';
  import { advancedHelp } from './advanced-help';
  import { distanceColor } from './quality-slider';
  let {
    settings,
    onlyJpegTranscode,
    noAlphaInputs,
    noPerformanceInputs = false,
    unsupported,
    update,
    updateNumber
  }: {
    settings: Settings;
    open?: boolean;
    onopenchange?: (open: boolean) => void;
    onlyJpegTranscode: boolean;
    noAlphaInputs: boolean;
    noPerformanceInputs?: boolean;
    unsupported: (option: string) => boolean;
    update: (patch: Partial<Settings>) => void;
    updateNumber: (
      key: 'noiseIso' | 'fasterDecoding' | 'alphaDistance',
      input: HTMLInputElement
    ) => void;
  } = $props();
  const defaults = defaultSettings();
  const performanceDisabled = $derived(onlyJpegTranscode || noPerformanceInputs);
  function jpegMode(value: Settings): 'transcode' | 'fallback' | 'encode' {
    if (value.distance > 0 && (value.compareNearLossless || value.compareJpegTranscode) && (value.forceVardct || value.outputBitDepth !== 'auto')) return 'encode';
    return !value.forceVardct && value.outputBitDepth === 'auto'
      ? 'transcode'
      : value.jpegFallback && value.outputBitDepth === 'auto' && (value.distance > 0 || value.preset === 'lossless')
        ? 'fallback'
        : 'encode';
  }
</script>

<div class="checks">
  <SettingsGroup
    title="Encoding and source color"
    onreset={settingsGroupReset(
      settings,
      defaults,
      [
        'mathMode',
        'iffColor',
        'exrAssumeSrgb',
        'assumeUntaggedSrgb',
        'forceVardct',
        'jpegFallback'
      ],
      update
    )}
  >
    <SettingsRow>
      <ResponsiveField
        label="Encoding mode"
        help={advancedHelp.mode}
        helpLabel="About encoding mode"
        onreset={settings.mathMode !== defaults.mathMode
          ? () => update({ mathMode: defaults.mathMode })
          : undefined}
        resetDisabled={onlyJpegTranscode}
      >
        {#snippet children(attributes)}<Select
            {...attributes}
            fitOptions
            disabled={onlyJpegTranscode}
            value={settings.mathMode}
            onchange={(event) =>
              update({
                mathMode: event.currentTarget.value as Settings['mathMode'],
                noise: false
              })}
          >
            <option value="vardct">VarDCT</option><option value="modular">Modular</option>
          </Select>{/snippet}
      </ResponsiveField>
    </SettingsRow>
    <SettingsRow>
      <ResponsiveField
        label="IFF source color"
        helpLabel="About IFF source color"
        onreset={settings.iffColor !== defaults.iffColor
          ? () => update({ iffColor: defaults.iffColor })
          : undefined}
        help={{
          heading: 'IFF source color',
          text: 'Maya IFF does not reliably identify its color space. Choose the source interpretation; the wrong choice changes the meaning of its colors.'
        }}
      >
        {#snippet children(attributes)}<Select
            {...attributes}
            fitOptions
            value={settings.iffColor}
            onchange={(event) =>
              update({ iffColor: event.currentTarget.value as Settings['iffColor'] })}
          >
            <option value="unknown">Auto — review when needed</option>
            <option value="srgb">sRGB</option>
            <option value="linear-srgb">Linear sRGB</option>
            <option value="acescg">ACEScg (linear AP1)</option>
          </Select>{/snippet}
      </ResponsiveField>
    </SettingsRow>
    <SettingsRow>
      <ResponsiveField
        label="Untagged EXR color"
        helpLabel="About untagged EXR color"
        help={advancedHelp.exr}
        onreset={settings.exrAssumeSrgb !== defaults.exrAssumeSrgb
          ? () => update({ exrAssumeSrgb: defaults.exrAssumeSrgb })
          : undefined}
      >
        {#snippet children(attributes)}<Select
            {...attributes}
            fitOptions
            value={settings.exrAssumeSrgb ? 'linear-srgb' : 'review'}
            onchange={(event) =>
              update({ exrAssumeSrgb: event.currentTarget.value === 'linear-srgb' })}
          >
            <option value="review">Auto — review when needed</option>
            <option value="linear-srgb">Assume linear sRGB</option>
          </Select>{/snippet}
      </ResponsiveField>
    </SettingsRow>
    <SettingsRow>
      <ResponsiveField
        label="Assume untagged images are sRGB"
        helpLabel="About untagged image color"
        help={{
          heading: 'Untagged image color',
          text: 'Treat untagged images as sRGB during conversion. EXR and IFF use their own color settings. Automatic removal of untagged originals requires a separate opt-in under Original handling and exact verification.'
        }}
        onreset={settings.assumeUntaggedSrgb !== defaults.assumeUntaggedSrgb
          ? () => update({ assumeUntaggedSrgb: defaults.assumeUntaggedSrgb })
          : undefined}
      >
        {#snippet children(attributes)}<Checkbox
            {...attributes}
            label=""
            checked={settings.assumeUntaggedSrgb}
            oncheckedchange={(assumeUntaggedSrgb) => update({ assumeUntaggedSrgb })}
          />{/snippet}
      </ResponsiveField>
    </SettingsRow>
    <SettingsRow>
      <ResponsiveField
        label="JPEG handling"
        help={advancedHelp.jpeg}
        helpLabel="About JPEG handling"
        onreset={jpegMode(settings) !==
        jpegMode({
          ...defaults,
          outputBitDepth: settings.outputBitDepth,
          distance: settings.distance,
          compareNearLossless: settings.compareNearLossless,
          compareJpegTranscode: settings.compareJpegTranscode,
          preset: settings.preset
        })
          ? () => update({ forceVardct: defaults.forceVardct, jpegFallback: defaults.jpegFallback })
          : undefined}
      >
        {#snippet children(attributes)}<Select
            {...attributes}
            fitOptions
            value={jpegMode(settings)}
            onchange={(event) =>
              update({
                forceVardct: event.currentTarget.value !== 'transcode',
                jpegFallback: event.currentTarget.value === 'fallback'
              })}
          >
            <option value="transcode" disabled={settings.outputBitDepth !== 'auto'}>
              Lossless JPEG transcode
            </option>
            <option value="encode">{settings.distance > 0 && (settings.compareNearLossless || settings.compareJpegTranscode)
              ? 'Re-encode with comparison' : 'Re-encode pixels'}</option>
            <option
              value="fallback"
              disabled={settings.outputBitDepth !== 'auto' || (settings.distance === 0 && settings.preset !== 'lossless') || (settings.distance > 0 && (settings.compareNearLossless || settings.compareJpegTranscode))}
            >
              Re-encode with lossless fallback
            </option>
          </Select>{/snippet}
      </ResponsiveField>
    </SettingsRow>
  </SettingsGroup>
  <SettingsGroup
    title="Progressive rendering and performance"
    onreset={settingsGroupReset(
      settings,
      defaults,
      ['progressive', 'groupOrder', 'fasterDecoding', 'buffering'],
      update
    )}
  >
    <p class="hint">Available for PNG, supported JXL and TIFF, and lossy JPEG re-encoding.</p>
    <SettingsRow>
      <div class="help-row">
        <Checkbox
          label="Progressive rendering"
          disabled={performanceDisabled || unsupported('--progressive')}
          checked={settings.progressive}
          oncheckedchange={(progressive) => update({ progressive })}
        /><NoLagTooltipTrigger
          label="About progressive rendering"
          text={advancedHelp.progressive}
        />
        <ResetIcon visible={settings.progressive !== defaults.progressive}
            label="Progressive rendering"
            disabled={onlyJpegTranscode}
            onreset={() => update({ progressive: defaults.progressive })} />
      </div>
    </SettingsRow>
    {#if settings.progressive}<SettingsRow>
        <ResponsiveField
          label="Progressive loading order"
          help={advancedHelp.order}
          helpLabel="About progressive loading order"
          onreset={settings.groupOrder !== defaults.groupOrder
            ? () => update({ groupOrder: defaults.groupOrder })
            : undefined}
          resetDisabled={onlyJpegTranscode || unsupported('--group_order')}
        >
          {#snippet children(attributes)}<Select
              {...attributes}
              fitOptions
              disabled={performanceDisabled || unsupported('--progressive') || unsupported('--group_order')}
              value={settings.groupOrder}
              onchange={(event) =>
                update({ groupOrder: event.currentTarget.value as Settings['groupOrder'] })}
            >
              <option value="auto">Encoder default</option><option value="scanline">
                Scanline
              </option><option value="center">Center first</option>
            </Select>{/snippet}
        </ResponsiveField>
      </SettingsRow>{/if}
    <SettingsRow>
      <SliderField
        horizontal
        quietInput
        showLabelReset
        label="Faster decoding (0–4)"
        help={advancedHelp.faster}
        disabled={performanceDisabled || unsupported('--faster_decoding')}
        min={0}
        max={4}
        step={1}
        value={settings.fasterDecoding}
        resetValue={0}
        onvaluechange={(fasterDecoding) => update({ fasterDecoding })}
      />
    </SettingsRow>
    <SettingsRow>
      <ResponsiveField
        label="Encoder input buffering"
        help={advancedHelp.buffering}
        onreset={settings.buffering !== defaults.buffering
          ? () => update({ buffering: defaults.buffering })
          : undefined}
        resetDisabled={onlyJpegTranscode || unsupported('--buffering')}
      >
        {#snippet children(attributes)}<Select
            {...attributes}
            fitOptions
            disabled={performanceDisabled || unsupported('--buffering')}
            value={settings.buffering}
            onchange={(event) =>
              update({ buffering: event.currentTarget.value as Settings['buffering'] })}
          >
            <option value="auto">Auto</option><option value="full">Full image</option><option
              value="streaming"
            >
              Streaming
            </option>
          </Select>{/snippet}
      </ResponsiveField>
    </SettingsRow>
  </SettingsGroup>
  <SettingsGroup
    title="Transparency"
    onreset={settingsGroupReset(settings, defaults, ['alphaDistance', 'keepInvisible'], update)}
  >
    <p class="hint">Available for PNG and supported JXL re-encoding.</p>
    <SettingsRow>
      <SliderField
        horizontal
        quietInput
        showLabelReset
        label="Alpha distance (0–25)"
        help={advancedHelp.alpha}
        colorForValue={distanceColor}
        disabled={noAlphaInputs || unsupported('--alpha_distance')}
        min={0}
        max={25}
        step={0.1}
        value={settings.alphaDistance}
        resetValue={defaults.alphaDistance}
        onvaluechange={(alphaDistance) => update({ alphaDistance })}
      />
    </SettingsRow>
    <SettingsRow>
      <div class="help-row">
        <Checkbox
          label="Preserve RGB beneath fully transparent pixels"
          disabled={noAlphaInputs || unsupported('--keep_invisible')}
          checked={settings.keepInvisible}
          oncheckedchange={(keepInvisible) => update({ keepInvisible })}
        /><NoLagTooltipTrigger
          label="About colors under transparency"
          text={advancedHelp.invisible}
        />
        <ResetIcon visible={settings.keepInvisible !== defaults.keepInvisible}
            label="Preserve RGB beneath fully transparent pixels"
            disabled={noAlphaInputs || unsupported('--keep_invisible')}
            onreset={() => update({ keepInvisible: defaults.keepInvisible })} />
      </div>
    </SettingsRow>
  </SettingsGroup>
  <SettingsGroup
    title="Noise"
    onreset={settingsGroupReset(settings, defaults, ['noise', 'noiseIso'], update)}
  >
    <SettingsRow>
      <div class="noise">
        <Checkbox
          label="Photon noise synthesis"
          disabled={!settings.noise && (onlyJpegTranscode || settings.mathMode !== 'vardct' || settings.distance <= 0 || unsupported('--photon_noise_iso'))}
          checked={settings.noise}
          oncheckedchange={(noise) => update({ noise })}
        />
        <NoLagTooltipTrigger label="About photon noise synthesis" text={advancedHelp.noise} />
        <ResetIcon visible={settings.noise !== defaults.noise}
            label="Photon noise synthesis"
            disabled={onlyJpegTranscode ||
              settings.mathMode === 'modular' ||
              settings.distance === 0}
            onreset={() => update({ noise: defaults.noise })} />
      </div>
    </SettingsRow>
    {#if settings.noise}<SettingsRow>
        <ResponsiveField label="Noise strength" help={advancedHelp.iso} helpLabel="About noise strength">
          {#snippet children(attributes)}<Select {...attributes} fitOptions
            value={['100', '400', '800', '1600', '3200'].includes(String(settings.noiseIso)) ? String(settings.noiseIso) : 'custom'}
            onchange={(event) => { if (event.currentTarget.value !== 'custom') update({ noiseIso: Number(event.currentTarget.value) }); }}>
            <option value="100">Subtle · ISO 100</option>
            <option value="400">Light · ISO 400</option>
            <option value="800">Moderate · ISO 800</option>
            <option value="1600">Strong · ISO 1600</option>
            <option value="3200">Very strong · ISO 3200</option>
            <option value="custom">Custom</option>
          </Select>{/snippet}
        </ResponsiveField>
      </SettingsRow><SettingsRow>
        <ResponsiveField
          label="ISO"
          help={advancedHelp.iso}
          helpLabel="About noise ISO"
          onreset={settings.noiseIso !== defaults.noiseIso
            ? () => update({ noiseIso: defaults.noiseIso })
            : undefined}
          resetDisabled={onlyJpegTranscode || !settings.noise}
        >
          {#snippet children(attributes)}<NumberInput
              {...attributes}
              min={1}
              max={100000}
              disabled={onlyJpegTranscode || !settings.noise}
              value={settings.noiseIso}
              required
              resetValue={defaults.noiseIso}
              onchange={(event) => updateNumber('noiseIso', event.currentTarget)}
            />{/snippet}
        </ResponsiveField>
      </SettingsRow>{/if}
  </SettingsGroup>
</div>

<style>
  .checks {
    display: grid;
    gap: 8px;
    margin-top: 0;
  }
  .noise {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }
  .help-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
</style>
