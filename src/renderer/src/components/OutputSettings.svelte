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
  import AutoSizeTextarea from './ui/controls/AutoSizeTextarea.svelte';
  import ResetIcon from './ui/controls/ResetIcon.svelte';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  import { outputFilenamePreview } from '../lib/output-filename-preview';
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
  const selectedFile = $derived(model.files.find((file) => file.id === model.selectedId) ?? model.files[0]);
  const previewFilename = $derived(outputFilenamePreview(model.settings, selectedFile));
  const filenameChoices: { key: 'filenameHdr' | 'filenameMode' | 'filenameBitDepth' | 'filenameColor' | 'filenameProgressive' | 'filenameNoise'; label: string }[] = [
    { key: 'filenameHdr', label: 'HDR' }, { key: 'filenameMode', label: 'Encoding mode' },
    { key: 'filenameBitDepth', label: 'Bit depth' }, { key: 'filenameColor', label: 'Color space' },
    { key: 'filenameProgressive', label: 'Progressive' }, { key: 'filenameNoise', label: 'Photon noise' }
  ];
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
            variant="danger"
            disabled={model.running || !model.ready || pageIsDefault}
            onclick={() => (pendingReset = activeTab as OutputPage)}
          >
            Reset this page's settings
          </Button>
        </div>
        <div class="settings-page-scroll">
        <fieldset disabled={model.running || !model.ready}>
          {#if activeTab === 'output-filenames'}
            <div class="filename-groups">
            <SettingsGroup
              title="Output filenames"
              onreset={settingsGroupReset(model.settings, defaults, ['stripFilenameBrackets', 'outputPrefix', 'outputSuffix'], update)}
              resetDisabled={model.running || !model.ready}
            >
              <SettingsRow>
                <Checkbox label="Remove existing bracketed text from input filenames"
                  checked={model.settings.stripFilenameBrackets}
                  oncheckedchange={(stripFilenameBrackets) => update({ stripFilenameBrackets })} />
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
                <p class="hint">Estimated filename: {previewFilename}</p>
              </SettingsRow>
              {#if selectedFile && /\.(?:jpe?g|jpe|jfif)$/i.test(selectedFile.name) && model.settings.jpegFallback}
                <SettingsRow><p class="hint">JPEG fallback may change the final name.</p></SettingsRow>
              {/if}
            </SettingsGroup>
            <SettingsGroup
              title="Filename details"
              onreset={settingsGroupReset(model.settings, defaults, ['appendNames', 'filenameHdr', 'filenameMode', 'filenameBitDepth', 'filenameColor', 'filenameProgressive', 'filenameNoise'], update)}
              resetDisabled={model.running || !model.ready}
              help={{ heading: 'Filename details', text: 'Choose which available encoding and source details appear in output filenames. The final name can change after source inspection or JPEG fallback.' }}
            >
              <SettingsRow>
                <div class="reset-row">
                  <Checkbox
                    label="Append encoding settings to filenames"
                    checked={model.settings.appendNames}
                    oncheckedchange={(appendNames) => update({ appendNames })}
                  /><ResetIcon visible={model.settings.appendNames !== defaults.appendNames}
                      label="Append encoding settings to filenames"
                      disabled={model.running || !model.ready}
                      onreset={() => update({ appendNames: defaults.appendNames })} />
                </div>
              </SettingsRow>

              <SettingsRow>
                <div class="filename-field">
                  <span id="filename-details-label">Include details</span>
                  <div class="filename-options" role="group" aria-labelledby="filename-details-label">
                    {#each filenameChoices as choice}
                      <Checkbox label={choice.label} checked={model.settings[choice.key]}
                        disabled={!model.settings.appendNames}
                        oncheckedchange={(checked) => update({ [choice.key]: checked })} />
                    {/each}
                  </div>
                </div>
              </SettingsRow>
            </SettingsGroup>
            <SettingsGroup
              title="Existing output"
              onreset={settingsGroupReset(model.settings, defaults, ['existingAction'], update)}
              resetDisabled={model.running || !model.ready}
            >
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
                        <option value="overwrite">Overwrite</option><option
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
            </div>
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
                    /><ResetIcon visible={model.settings.copyOutputCreationTime !== defaults.copyOutputCreationTime}
                        label="Copy creation date"
                        disabled={model.running || !model.ready}
                        onreset={() =>
                          update({ copyOutputCreationTime: defaults.copyOutputCreationTime })} />
                  </div>
                </SettingsRow>
                <SettingsRow>
                  <div class="reset-row">
                    <Checkbox
                      label="Copy modification date"
                      checked={model.settings.copyOutputModifiedTime}
                      oncheckedchange={(copyOutputModifiedTime) =>
                        update({ copyOutputModifiedTime })}
                    /><ResetIcon visible={model.settings.copyOutputModifiedTime !== defaults.copyOutputModifiedTime}
                        label="Copy modification date"
                        disabled={model.running || !model.ready}
                        onreset={() =>
                          update({ copyOutputModifiedTime: defaults.copyOutputModifiedTime })} />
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
  </div>
</div>
{#if pendingReset}
  <ConfirmDialog
    open
    destructive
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
  .filename-groups { display: grid; gap: var(--section-space); }
  .filename-field { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 2fr); align-items: center; gap: var(--row-space); }
  .filename-field > span { font-size: calc(12px * var(--text-scale, 1)); }
  .filename-options { display: flex; flex-wrap: wrap; gap: 12px 20px; }
  @container (max-width: 420px) {
    .filename-field { grid-template-columns: minmax(0, 1fr); gap: 6px; }
  }
  .reset-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .output-settings {
    min-width: 0;
    min-height: 0;
    height: 100%;
  }
  .output-actions {
    display: flex;
    flex: none;
    justify-content: flex-end;
    padding: var(--section-space) var(--section-space) 16px 0;
  }
  .output-layout-container {
    container-type: inline-size;
    min-width: 0;
    height: 100%;
  }
  .output-layout {
    display: grid;
    height: 100%;
    min-height: 0;
    grid-template-columns: minmax(130px, 180px) minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    align-items: stretch;
    gap: var(--section-space);
    padding: 0 0 0 var(--section-space);
  }
  [role='tabpanel']:not([hidden]) {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .settings-page-scroll {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    padding-inline-end: var(--section-space);
    padding-block-end: var(--section-space);
  }
  @container (max-width: 800px) {
    .output-layout {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: auto minmax(0, 1fr);
      row-gap: 0;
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
    left: var(--control-padding-x);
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
    font-size: calc(12px * var(--text-scale, 1));
  }
  .no-options:not([hidden]) {
    display: flex;
    align-items: center;
    min-height: var(--control-height);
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
