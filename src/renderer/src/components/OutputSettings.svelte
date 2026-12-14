<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { Settings } from '../../../shared/types';
  import { readActiveTab, saveActiveTab } from '../lib/preferences/active-tabs';
  import { defaultSettings } from '../../../shared/settings';
  import { resetOutputPage, type OutputPage } from '../../../shared/output-settings';
  import { settingsGroupReset } from '../../../shared/settings-group-reset';
  import { Button, Checkbox, Select, TextInput } from './ui/controls';
  import { ResponsiveField } from './ui/layout';
  import SettingsGroup from './ui/layout/SettingsGroup.svelte';
  import SettingsRow from './ui/layout/SettingsRow.svelte';
  import OriginalSettings from './OriginalSettings.svelte';
  import SettingsTabs from './ui/layout/SettingsTabs.svelte';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  import OriginalReview from './OriginalReview.svelte';
  import AutoSizeTextarea from './ui/controls/AutoSizeTextarea.svelte';
  import ResetIcon from './ui/controls/ResetIcon.svelte';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  import { iffColorLabel } from '../../../shared/iff-color-label';
  let { model }: { model: AppController } = $props();
  let existingOutputOpen = $state(false);
  let activeTab = $state(readActiveTab('output'));
  let pendingReset = $state<OutputPage | null>(null);
  const defaults = defaultSettings();
  const pageDefaults = $derived(resetOutputPage(model.settings, activeTab as OutputPage));
  const pageIsDefault = $derived(
    (Object.keys(model.settings) as (keyof Settings)[]).every(
      (key) => model.settings[key] === pageDefaults[key]
    )
  );
  const tabs = [
    { id: 'output-filenames', label: 'Output filenames' },
    { id: 'output-folder', label: 'Output folder' },
    { id: 'original-handling', label: 'Original handling' },
    { id: 'protected-originals', label: 'Protected originals' },
    { id: 'moved-original-filenames', label: 'Moved original filenames' }
  ];
  const previewJpegTranscode = $derived(
    /\.(?:jpe?g|jpe|jfif)$/i.test(
      model.files.find((file) => file.id === model.selectedId)?.name ?? ''
    ) &&
      !model.settings.forceVardct &&
      model.settings.outputBitDepth === 'auto'
  );
  const previewIffColor = $derived(
    iffColorLabel(
      model.files.find((file) => file.id === model.selectedId)?.path ?? '',
      model.settings.iffColor
    )
  );
  function update(patch: Partial<Settings>): void {
    model.updateSettings({ ...model.settings, ...patch });
  }
</script>

<div class="output-settings">
  <div class="output-layout-container">
    <div class="output-layout">
      <SettingsTabs
        orientation="vertical"
        {tabs}
        bind:value={activeTab}
        onvaluechange={(value) => saveActiveTab('output', value)}
        label="Output settings"
        idPrefix="output-settings"
      />
      {#each tabs as tab (tab.id)}
        {#if tab.id !== activeTab}<div
            role="tabpanel"
            id={`output-settings-${tab.id}-panel`}
            aria-labelledby={`output-settings-${tab.id}-tab`}
            hidden
          ></div>{/if}
      {/each}
      <div
        role="tabpanel"
        id={`output-settings-${activeTab}-panel`}
        aria-labelledby={`output-settings-${activeTab}-tab`}
      >
        <div class="output-actions">
          <Button
            size="sm"
            disabled={model.running || !model.ready || pageIsDefault}
            onclick={() => (pendingReset = activeTab as OutputPage)}
          >
            Reset this page's settings
          </Button>
        </div>
        <fieldset disabled={model.running || !model.ready}>
          {#if activeTab === 'output-filenames'}
            <SettingsGroup
              title="Output filenames"
              onreset={!pageIsDefault
                ? () => model.updateSettings(resetOutputPage(model.settings, 'output-filenames'))
                : undefined}
              resetDisabled={model.running || !model.ready}
              help={{
                heading: 'Output filenames',
                text: 'Detected HDR, source bit depths of 10 bits or more, and the chosen IFF color space are always included in output filenames.'
              }}
            >
              <SettingsRow>
                <div class="reset-row">
                  <Checkbox
                    label="Append encoding settings to filenames"
                    checked={model.settings.appendNames}
                    oncheckedchange={(appendNames) => update({ appendNames })}
                  />{#if model.settings.appendNames !== defaults.appendNames}<ResetIcon
                      label="Append encoding settings to filenames"
                      disabled={model.running || !model.ready}
                      onreset={() => update({ appendNames: defaults.appendNames })}
                    />{/if}
                </div>
              </SettingsRow>

              <SettingsRow>
                <ResponsiveField
                  label="Output filename prefix"
                  onreset={model.settings.outputPrefix !== defaults.outputPrefix
                    ? () => update({ outputPrefix: defaults.outputPrefix })
                    : undefined}
                  resetDisabled={model.running || !model.ready}
                >
                  {#snippet children(attributes)}<TextInput
                      {...attributes}
                      value={model.settings.outputPrefix}
                      maxlength={100}
                      onchange={(event) => update({ outputPrefix: event.currentTarget.value })}
                    />{/snippet}
                </ResponsiveField>
              </SettingsRow>
              <SettingsRow>
                <ResponsiveField
                  label="Output filename suffix"
                  onreset={model.settings.outputSuffix !== defaults.outputSuffix
                    ? () => update({ outputSuffix: defaults.outputSuffix })
                    : undefined}
                  resetDisabled={model.running || !model.ready}
                >
                  {#snippet children(attributes)}<TextInput
                      {...attributes}
                      value={model.settings.outputSuffix}
                      maxlength={100}
                      onchange={(event) => update({ outputSuffix: event.currentTarget.value })}
                    />{/snippet}
                </ResponsiveField>
              </SettingsRow>
              <SettingsRow>
                <p class="hint">
                  Example: {model.settings.outputPrefix}photo{model.settings.outputSuffix}{model
                    .settings.appendNames
                    ? previewJpegTranscode
                      ? ` [JPEG transcode e${model.settings.effort}]`
                      : ` [d${String(model.settings.distance).replace('.', '-')} e${model.settings.effort}${model.settings.outputBitDepth !== 'auto' ? ` out-${model.settings.outputBitDepth}bit` : ''}${model.settings.progressive ? ' prog' : ''}${model.settings.noise && model.settings.distance > 0 && model.settings.mathMode === 'vardct' ? ` noise${model.settings.noiseIso}` : ''}${previewIffColor ? ` ${previewIffColor}` : ''}]`
                    : previewIffColor
                      ? ` [${previewIffColor}]`
                      : ''}.jxl Detected source properties and JPEG fallback may change the final
                  name.
                </p>
              </SettingsRow>
              <SettingsRow>
                <ResponsiveField
                  label="Existing output"
                  onreset={model.settings.existingAction !== defaults.existingAction
                    ? () => update({ existingAction: defaults.existingAction })
                    : undefined}
                  resetDisabled={model.running || !model.ready}
                >
                  {#snippet children(attributes)}<div
                      class="existing-output"
                      use:noLagTooltip={model.settings.existingAction === 'overwrite' &&
                      !existingOutputOpen
                        ? {
                            heading: 'Overwrite existing output',
                            text: 'An existing output at the destination will be replaced after the new conversion is verified.',
                            tone: 'warning'
                          }
                        : undefined}
                    >
                      <Select
                        fitOptions
                        bind:open={existingOutputOpen}
                        class="existing-output-select"
                        {...attributes}
                        value={model.settings.existingAction}
                        onchange={(event) =>
                          update({
                            existingAction: event.currentTarget.value as Settings['existingAction']
                          })}
                      >
                        <option value="overwrite" data-warning>Overwrite</option><option
                          value="skip"
                        >
                          Skip
                        </option>
                        <option value="rename-old">Rename old</option><option value="rename-new">
                          Rename new
                        </option>
                      </Select>
                      {#if model.settings.existingAction === 'overwrite'}<span
                          class="overwrite-warning"
                        >
                          <span class="warning-spacer" aria-hidden="true">Overwrite</span>
                          <span class="warning-icon" aria-hidden="true">⚠</span>
                        </span>{/if}
                    </div>{/snippet}
                </ResponsiveField>
              </SettingsRow>
            </SettingsGroup>
          {:else if activeTab === 'output-folder'}
            <div class="output-folder">
              <SettingsGroup
                title="Output folder"
                onreset={settingsGroupReset(
                  model.settings,
                  defaults,
                  ['outputMode', 'outputDir', 'subfolder'],
                  update
                )}
                resetDisabled={model.running || !model.ready}
              >
                <SettingsRow>
                  <ResponsiveField
                    label="Output folder"
                    onreset={model.settings.outputMode !== defaults.outputMode
                      ? () => update({ outputMode: defaults.outputMode })
                      : undefined}
                    resetDisabled={model.running || !model.ready}
                  >
                    {#snippet children(attributes)}<Select
                        fitOptions
                        {...attributes}
                        value={model.settings.outputMode}
                        onchange={(event) =>
                          update({
                            outputMode: event.currentTarget.value as Settings['outputMode']
                          })}
                      >
                        <option value="subfolder">Subfolder beside each input</option>
                        <option value="original">Input file folder</option><option value="specific">
                          Specific directory
                        </option>
                      </Select>{/snippet}
                  </ResponsiveField>
                </SettingsRow>
                <SettingsRow hidden={model.settings.outputMode !== 'original'}>
                  <p class="folder no-options" hidden={model.settings.outputMode !== 'original'}>
                    No options
                  </p>
                </SettingsRow>
                <SettingsRow hidden={model.settings.outputMode !== 'subfolder'}>
                  <div class="folder" hidden={model.settings.outputMode !== 'subfolder'}>
                    <ResponsiveField
                      label="Subfolder name"
                      onreset={model.settings.subfolder !== defaults.subfolder
                        ? () => update({ subfolder: defaults.subfolder })
                        : undefined}
                      resetDisabled={model.running || !model.ready}
                    >
                      {#snippet children(attributes)}<TextInput
                          {...attributes}
                          value={model.settings.subfolder}
                          required
                          disabled={model.settings.outputMode !== 'subfolder'}
                          resetValue={defaultSettings().subfolder}
                          maxlength={100}
                          onchange={(event) => {
                            if (
                              event.currentTarget.validity.valid &&
                              event.currentTarget.value.length > 0
                            )
                              update({ subfolder: event.currentTarget.value });
                          }}
                        />{/snippet}
                    </ResponsiveField>
                  </div>
                </SettingsRow>
                <SettingsRow hidden={model.settings.outputMode !== 'specific'}>
                  <div class="folder" hidden={model.settings.outputMode !== 'specific'}>
                    <ResponsiveField
                      label="Directory"
                      onreset={model.settings.outputDir !== defaults.outputDir
                        ? () => update({ outputDir: defaults.outputDir })
                        : undefined}
                      resetDisabled={model.running || !model.ready}
                    >
                      {#snippet children(attributes)}<div class="directory">
                          <AutoSizeTextarea
                            {...attributes}
                            value={model.settings.outputDir}
                            oninput={(event) => update({ outputDir: event.currentTarget.value })}
                            rows={1}
                            placeholder="Choose a directory"
                          />
                          <Button onclick={() => model.selectOutput()}>Browse…</Button>
                          <Button onclick={() => model.authorizeTypedOutput()}>Use typed folder</Button>
                          <Button onclick={() => model.setOutputToSelected()}>
                            Use selected input’s folder
                          </Button>
                        </div>{/snippet}
                    </ResponsiveField>
                  </div>
                </SettingsRow>
              </SettingsGroup>
              <SettingsGroup
                title="Output file dates"
                onreset={settingsGroupReset(
                  model.settings,
                  defaults,
                  ['copyOutputCreationTime', 'copyOutputModifiedTime'],
                  update
                )}
                resetDisabled={model.running || !model.ready}
                help={{
                  heading: 'Output file dates',
                  text: 'Copy the original file dates onto the JXL. If a date cannot be verified, the original is kept.'
                }}
              >
                <SettingsRow>
                  <div class="reset-row">
                    <Checkbox
                      label="Copy creation date"
                      checked={model.settings.copyOutputCreationTime}
                      oncheckedchange={(copyOutputCreationTime) =>
                        update({ copyOutputCreationTime })}
                    />{#if model.settings.copyOutputCreationTime !== defaults.copyOutputCreationTime}<ResetIcon
                        label="Copy creation date"
                        disabled={model.running || !model.ready}
                        onreset={() =>
                          update({ copyOutputCreationTime: defaults.copyOutputCreationTime })}
                      />{/if}
                  </div>
                </SettingsRow>
                <SettingsRow>
                  <div class="reset-row">
                    <Checkbox
                      label="Copy modification date"
                      checked={model.settings.copyOutputModifiedTime}
                      oncheckedchange={(copyOutputModifiedTime) =>
                        update({ copyOutputModifiedTime })}
                    />{#if model.settings.copyOutputModifiedTime !== defaults.copyOutputModifiedTime}<ResetIcon
                        label="Copy modification date"
                        disabled={model.running || !model.ready}
                        onreset={() =>
                          update({ copyOutputModifiedTime: defaults.copyOutputModifiedTime })}
                      />{/if}
                  </div>
                </SettingsRow>
              </SettingsGroup>
            </div>
          {:else}
            <OriginalSettings
              {model}
              section={activeTab as
                'original-handling' | 'protected-originals' | 'moved-original-filenames'}
            />
          {/if}
        </fieldset>
      </div>
    </div>
  </div>
  <OriginalReview {model} />
</div>
{#if pendingReset}
  <ConfirmDialog
    open
    title="Reset page settings?"
    message={`Reset ${tabs.find((tab) => tab.id === pendingReset)?.label ?? 'this page'} settings to their defaults? Other pages will not change.`}
    confirmLabel="Reset settings"
    oncancel={() => (pendingReset = null)}
    onconfirm={() => {
      const page = pendingReset;
      pendingReset = null;
      if (page && model.ready && !model.running)
        model.updateSettings(resetOutputPage(model.settings, page));
    }}
  />
{/if}

<style>
  .reset-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .output-settings {
    min-width: 0;
  }
  .output-actions {
    display: flex;
    justify-content: flex-end;
    margin-bottom: 16px;
  }
  .output-layout-container {
    container-type: inline-size;
    min-width: 0;
  }
  .output-layout {
    display: grid;
    grid-template-columns: minmax(130px, 180px) minmax(0, 1fr);
    align-items: start;
    gap: 18px;
  }
  [role='tabpanel'] {
    min-width: 0;
  }
  @container (max-width: 800px) {
    .output-layout {
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }
  }
  fieldset:not(.output-group) {
    padding: 0;
  }
  .existing-output {
    position: relative;
    min-width: 0;
    width: max-content;
    max-width: 100%;
  }
  .overwrite-warning {
    position: absolute;
    top: 50%;
    left: 11px;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    pointer-events: none;
    transform: translateY(-50%);
  }
  .warning-spacer {
    visibility: hidden;
  }
  .warning-icon {
    color: #e6ad3c;
    font: 600 11px/1 sans-serif;
    text-shadow: 0 1px 3px #000b;
  }
  .no-options {
    margin-bottom: 0;
    color: var(--muted);
    font-size: 12px;
  }
  .no-options:not([hidden]) {
    display: flex;
    align-items: center;
    min-height: 36px;
  }
  .directory :global(textarea) {
    max-width: 32rem;
  }
  .directory {
    display: flex;
    width: 100%;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
