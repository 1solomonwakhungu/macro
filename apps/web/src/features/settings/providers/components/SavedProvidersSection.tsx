import PlusIcon from '@icon/system/regular/plus.svg';
import StarIcon from '@icon/system/regular/star.svg';
import type { ProviderInstanceView } from '@service-auth/providers-types';
import { Badge, Button, ToggleSwitch } from '@ui';
import { For, Show } from 'solid-js';
import {
  MachineCardError,
  MachineSection,
} from '../../components/connected-runtimes-section';
import { ConnectAction } from '../../integration-ui';
import { SettingsCard } from '../../primitives';
import {
  apiProtocolDisplayLabel,
  harnessDisplayLabel,
} from '../core/provider-form';
import { ProviderIconGlyph } from './ProviderIconGlyph';

export function SavedProvidersSection(props: {
  instances: readonly ProviderInstanceView[];
  loading: boolean;
  error: boolean;
  busyId?: string;
  onAdd: () => void;
  onEdit: (instance: ProviderInstanceView) => void;
  onToggleEnabled: (instance: ProviderInstanceView, enabled: boolean) => void;
  onSetDefault: (instance: ProviderInstanceView) => void;
  onDelete: (instance: ProviderInstanceView) => void;
}) {
  return (
    <div data-settings-target="custom-providers">
      <div class="mb-3 flex flex-wrap items-center justify-between gap-2 px-6">
        <h2 class="text-sm font-semibold text-ink">
          Custom providers &amp; saved instances
        </h2>
        <Show when={props.instances.length > 0}>
          <span class="text-xs text-ink-extra-muted">
            {props.instances.length === 1
              ? '1 configured'
              : `${props.instances.length} configured`}
          </span>
        </Show>
      </div>
      <SettingsCard inset="wide">
        <Show when={props.error}>
          <MachineCardError>
            Could not load your configured providers. Try refreshing this page.
          </MachineCardError>
        </Show>
        <Show
          when={props.instances.length > 0}
          fallback={
            <Show when={!props.error} fallback={null}>
              <div class="flex flex-wrap items-center justify-between gap-4 px-6 py-5 @max-[480px]/settings-page:flex-col @max-[480px]/settings-page:items-start">
                <div class="min-w-0 flex-1">
                  <p class="text-sm font-medium text-ink">
                    {props.loading
                      ? 'Loading providers…'
                      : 'No custom providers configured yet'}
                  </p>
                  <p class="mt-1 text-sm text-ink-muted">
                    Add a custom API endpoint (such as Claude Proxy, OpenRouter,
                    or local Ollama) or an ACP Registry agent to route Workspace
                    AI and coding agents through your own credentials.
                  </p>
                </div>
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  onClick={props.onAdd}
                >
                  <PlusIcon class="size-3.5 shrink-0 pointer-events-none" />
                  Add provider
                </Button>
              </div>
            </Show>
          }
        >
          <For each={props.instances}>
            {(instance) => {
              const isBusy = () => props.busyId === instance.id;
              const modelCount = () => instance.customModels.length;
              return (
                <MachineSection aria-label={instance.displayName}>
                  <ProviderIconGlyph kind={instance.harness.kind} />
                  <div class="min-w-0 flex-1">
                    <div class="flex flex-wrap items-start justify-between gap-3">
                      <div class="flex min-w-0 flex-wrap items-center gap-2">
                        <h3 class="min-w-0 truncate text-sm/5 font-medium text-ink">
                          {instance.displayName}
                        </h3>
                        <span class="rounded-md bg-ink/5 px-1.5 py-0.5 font-mono text-[11px] text-ink-muted">
                          {instance.slug}
                        </span>
                        <Badge variant="secondary" size="xs">
                          {harnessDisplayLabel(instance.harness)}
                        </Badge>
                        <Badge variant="outline" size="xs">
                          {apiProtocolDisplayLabel(instance.apiProtocol)}
                        </Badge>
                        <Show when={instance.isDefaultForWorkspaceAi}>
                          <Badge variant="accent" size="xs">
                            <StarIcon class="size-3" />
                            Default for Workspace AI
                          </Badge>
                        </Show>
                        <Show when={!instance.enabled}>
                          <Badge variant="ghost" size="xs">
                            Disabled
                          </Badge>
                        </Show>
                      </div>
                      <div class="flex shrink-0 items-center gap-2">
                        <ToggleSwitch
                          size="sm"
                          checked={instance.enabled}
                          disabled={isBusy()}
                          aria-label={`Enable ${instance.displayName}`}
                          onChange={(checked) =>
                            props.onToggleEnabled(instance, checked)
                          }
                        />
                      </div>
                    </div>

                    <div class="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-ink-muted">
                      <Show when={instance.baseUrl}>
                        <span class="max-w-full truncate font-mono text-ink-muted">
                          {instance.baseUrl}
                        </span>
                      </Show>
                      <Show when={instance.hasApiKey}>
                        <span class="inline-flex items-center gap-1 rounded bg-success-bg px-1.5 py-0.5 text-[11px] font-medium text-success">
                          Key saved
                          <Show when={instance.apiKeyHint}>
                            <span class="font-mono">{instance.apiKeyHint}</span>
                          </Show>
                        </span>
                      </Show>
                      <Show when={modelCount() > 0 || instance.defaultModelId}>
                        <span>
                          {modelCount() > 0
                            ? modelCount() === 1
                              ? '1 model'
                              : `${modelCount()} models`
                            : 'Default model'}
                          <Show when={instance.defaultModelId}>
                            {` · Default: ${instance.defaultModelId}`}
                          </Show>
                        </span>
                      </Show>
                      <Show when={instance.secretEnvKeys.length > 0}>
                        <span>
                          {instance.secretEnvKeys.length === 1
                            ? '1 secret env var'
                            : `${instance.secretEnvKeys.length} secret env vars`}
                        </span>
                      </Show>
                    </div>

                    <div class="mt-3 flex flex-wrap items-center gap-1">
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        disabled={isBusy()}
                        onClick={() => props.onEdit(instance)}
                      >
                        Edit
                      </Button>
                      <Show
                        when={
                          !instance.isDefaultForWorkspaceAi && instance.enabled
                        }
                      >
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          disabled={isBusy()}
                          onClick={() => props.onSetDefault(instance)}
                        >
                          Set default
                        </Button>
                      </Show>
                      <ConnectAction
                        label="Delete"
                        variant="danger"
                        disabled={isBusy()}
                        onClick={() => props.onDelete(instance)}
                      />
                    </div>
                  </div>
                </MachineSection>
              );
            }}
          </For>
        </Show>
      </SettingsCard>
    </div>
  );
}
