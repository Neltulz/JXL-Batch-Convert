<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { Settings } from '../../../shared/types';
  import { defaultSettings } from '../../../shared/settings';
  import { Button, Checkbox, Select, TextInput } from './ui/controls';
  import { Field, Panel } from './ui/layout';
  let { model }: { model: AppController } = $props();
  function update(patch: Partial<Settings>): void {
    model.updateSettings({ ...model.settings, ...patch });
  }
</script>

<Panel heading="Output" bodyPadding="0 18px 18px">
  <fieldset disabled={model.running || !model.ready}>
    <Checkbox
      label="Append encoding settings to filenames"
      checked={model.settings.appendNames}
      oncheckedchange={(appendNames) => update({ appendNames })}
    />
    <div class="fields">
      <Field label="Existing output">
        {#snippet children(attributes)}<Select
            {...attributes}
            value={model.settings.existingAction}
            onchange={(event) =>
              update({ existingAction: event.currentTarget.value as Settings['existingAction'] })}
          >
            <option value="overwrite">Overwrite</option><option value="skip">Skip</option>
            <option value="rename-old">Rename old</option><option value="rename-new">
              Rename new
            </option>
          </Select>{/snippet}
      </Field>
      <Field label="Output folder">
        {#snippet children(attributes)}<Select
            {...attributes}
            value={model.settings.outputMode}
            onchange={(event) =>
              update({ outputMode: event.currentTarget.value as Settings['outputMode'] })}
          >
            <option value="subfolder">Subfolder beside each input</option>
            <option value="original">Input file folder</option><option value="specific">
              Specific directory
            </option>
          </Select>{/snippet}
      </Field>
    </div>
    {#if model.settings.outputMode === 'subfolder'}<div class="folder">
        <Field label="Subfolder name">
          {#snippet children(attributes)}<TextInput
              {...attributes}
              value={model.settings.subfolder}
              required
              resetValue={defaultSettings().subfolder}
              maxlength={100}
              onchange={(event) => {
                if (event.currentTarget.validity.valid && event.currentTarget.value.length > 0)
                  update({ subfolder: event.currentTarget.value });
              }}
            />{/snippet}
        </Field>
      </div>{/if}
    {#if model.settings.outputMode === 'specific'}<div class="folder">
        <Field label="Directory">
          {#snippet children(attributes)}<div class="directory">
              <TextInput
                {...attributes}
                value={model.settings.outputDir}
                readonly
                placeholder="Choose a directory"
              />
              <Button onclick={() => model.selectOutput()}>Browse…</Button>
              <Button onclick={() => model.setOutputToSelected()}>
                Use selected input’s folder
              </Button>
            </div>{/snippet}
        </Field>
      </div>{/if}
    <p class="hint">
      Detected HDR and source bit depths of 10 bits or more are always included in output filenames.
      Source files are preserved. Failed or cancelled conversions do not replace existing output.
    </p>
  </fieldset>
</Panel>

<style>
  fieldset {
    padding: 0;
  }
  .fields {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 200px), 1fr));
    gap: 18px;
  }
  .folder {
    margin-top: 16px;
  }
  .directory {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
