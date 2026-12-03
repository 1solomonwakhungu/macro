import { fireAndForget } from '@core/util/fireAndForget';
import { isDesktopPlatform } from '@core/util/platform';
import { ThrownResultError } from '@core/util/result';
import ArrowsClockwiseIcon from '@icon/system/regular/arrows-clockwise.svg';
import PlusIcon from '@icon/system/regular/plus.svg';
import TrashIcon from '@icon/system/regular/trash.svg';
import XIcon from '@icon/system/regular/x.svg';
import {
  isMacrodCommandUnavailable,
  macrodDiscoverModels,
} from '@macro/tauri/macrod';
import {
  useDiscoverSavedProviderModels,
  useDiscoverUnsavedProviderModels,
} from '@queries/auth/providers';
import type {
  ApiProtocol,
  CreateProviderInstance,
  DiscoveredModelOption,
  ProviderInstanceView,
  UpdateProviderInstance,
} from '@service-auth/providers-types';
import { Key } from '@solid-primitives/keyed';
import {
  ApiKeyInput,
  Badge,
  Button,
  Checkbox,
  Dialog,
  Input,
  Panel,
  SecretInput,
  Select,
  Spinner,
} from '@ui';
import { createMemo, createSignal, For, Show } from 'solid-js';
import {
  API_PROTOCOL_OPTIONS,
  applyBaseUrlChange,
  applyHarnessChange,
  buildCreateProviderPayload,
  buildUpdateProviderPayload,
  createEmptyProviderFormDraft,
  draftFromProviderInstance,
  HARNESS_SELECT_OPTIONS,
  type HarnessType,
  isPrivateOrLoopbackUrl,
  type MergedAcpRegistryAgent,
  normalizeDiscoveredModels,
  type ProviderEnvRow,
  type ProviderFormDraft,
  type ProviderFormErrors,
  type ProviderFormPreset,
  resolveModelDiscoveryStrategy,
  validateProviderBaseUrl,
  validateProviderDraft,
} from '../core/provider-form';

export type ProviderSaveResult =
  | {
      mode: 'create';
      payload: CreateProviderInstance;
      plainApiKey?: string;
      secretEnvVars?: Record<string, string>;
    }
  | {
      mode: 'edit';
      id: string;
      previousSlug: string;
      hadApiKey: boolean;
      payload: UpdateProviderInstance;
      plainApiKey?: string;
      clearApiKey: boolean;
      secretEnvVars?: Record<string, string>;
      removeSecretEnvKeys?: string[];
    };

function discoveryErrorMessage(error: unknown): string {
  if (error instanceof ThrownResultError && error.message) return error.message;
  if (error instanceof Error && error.message) return error.message;
  if (typeof error === 'string' && error) return error;
  return 'Could not discover models from this endpoint.';
}

let envRowCounter = 0;
function nextEnvRowId(): string {
  envRowCounter += 1;
  return `env-row-${envRowCounter}`;
}

export function ProviderFormDialog(props: {
  editing?: ProviderInstanceView;
  preset?: ProviderFormPreset;
  acpRegistryAgents: readonly MergedAcpRegistryAgent[];
  saving: boolean;
  onClose: () => void;
  onSave: (result: ProviderSaveResult) => Promise<void>;
}) {
  const initialDraft = (): ProviderFormDraft =>
    props.editing
      ? draftFromProviderInstance(props.editing)
      : createEmptyProviderFormDraft(props.preset ?? { kind: 'custom' });

  const [draft, setDraft] = createSignal<ProviderFormDraft>(initialDraft());
  const [errors, setErrors] = createSignal<ProviderFormErrors>({});
  const [manualModelId, setManualModelId] = createSignal('');
  const [manualModelLabel, setManualModelLabel] = createSignal('');

  const [discoveredModels, setDiscoveredModels] = createSignal<
    DiscoveredModelOption[]
  >([]);
  const [discoveryEndpoint, setDiscoveryEndpoint] = createSignal<string>();
  const [discoveryError, setDiscoveryError] = createSignal<string>();
  const [discoveringLocal, setDiscoveringLocal] = createSignal(false);

  const discoverUnsaved = useDiscoverUnsavedProviderModels();
  const discoverSaved = useDiscoverSavedProviderModels();

  const discovering = () =>
    discoveringLocal() || discoverUnsaved.isPending || discoverSaved.isPending;

  const isEditing = () => Boolean(props.editing);

  const liveUrlError = createMemo(
    () =>
      errors().baseUrl ?? validateProviderBaseUrl(draft().baseUrl) ?? undefined
  );

  const selectedModelIds = createMemo(
    () => new Set(draft().models.map((model) => model.id))
  );

  const harnessOption = createMemo(
    () =>
      HARNESS_SELECT_OPTIONS.find(
        (option) => option.value === draft().harnessType
      ) ?? HARNESS_SELECT_OPTIONS[0]!
  );

  const protocolOption = createMemo(
    () =>
      API_PROTOCOL_OPTIONS.find(
        (option) => option.value === draft().apiProtocol
      ) ?? API_PROTOCOL_OPTIONS[0]!
  );

  const acpAgentOptions = createMemo(() =>
    props.acpRegistryAgents.map((agent) => ({
      id: agent.id,
      label: `${agent.name} (${agent.id})`,
    }))
  );

  const selectedAcpOption = createMemo(() =>
    acpAgentOptions().find(
      (option) => option.id === draft().acpRegistryAgentId.trim()
    )
  );

  const defaultModelOptions = createMemo(() => {
    const models = draft().models;
    const defaultId = draft().defaultModelId.trim();
    const hasDefault =
      Boolean(defaultId) && models.some((model) => model.id === defaultId);
    return [
      { id: '', label: 'None (use first model or runtime default)' },
      ...(defaultId && !hasDefault
        ? [{ id: defaultId, label: `${defaultId} (saved default)` }]
        : []),
      ...models.map((model) => ({
        id: model.id,
        label: model.label ? `${model.label} (${model.id})` : model.id,
      })),
    ];
  });

  const selectedDefaultModelOption = createMemo(
    () =>
      defaultModelOptions().find(
        (option) => option.id === draft().defaultModelId.trim()
      ) ?? defaultModelOptions()[0]!
  );

  const updateDraft = (
    updater: (current: ProviderFormDraft) => ProviderFormDraft
  ) => {
    setDraft(updater);
    setErrors({});
  };

  const toggleModelSelection = (id: string, label?: string | null) => {
    const trimmedId = id.trim();
    if (!trimmedId) return;
    updateDraft((current) => {
      const exists = current.models.some((model) => model.id === trimmedId);
      const nextModels = exists
        ? current.models.filter((model) => model.id !== trimmedId)
        : [
            ...current.models,
            label?.trim()
              ? { id: trimmedId, label: label.trim() }
              : { id: trimmedId },
          ];
      const nextDefault =
        exists && current.defaultModelId === trimmedId
          ? (nextModels[0]?.id ?? '')
          : !current.defaultModelId && nextModels.length === 1
            ? trimmedId
            : current.defaultModelId;
      return {
        ...current,
        models: nextModels,
        defaultModelId: nextDefault,
      };
    });
  };

  const handleAddManualModel = () => {
    const id = manualModelId().trim();
    if (!id) return;
    const label = manualModelLabel().trim();
    updateDraft((current) => {
      if (current.models.some((model) => model.id === id)) return current;
      const nextModels = [...current.models, label ? { id, label } : { id }];
      return {
        ...current,
        models: nextModels,
        defaultModelId: current.defaultModelId || id,
      };
    });
    setManualModelId('');
    setManualModelLabel('');
  };

  const handleDiscoverModels = async () => {
    if (discovering()) return;
    setDiscoveryError(undefined);

    const strategy = resolveModelDiscoveryStrategy({
      draft: draft(),
      original: props.editing,
      isDesktop: isDesktopPlatform(),
    });

    if (strategy.kind === 'invalid') {
      setDiscoveryError(strategy.error);
      return;
    }

    try {
      if (strategy.kind === 'desktop-macrod') {
        setDiscoveringLocal(true);
        try {
          const response = await macrodDiscoverModels({
            baseUrl: strategy.baseUrl,
            apiKey: strategy.apiKey,
            protocol: strategy.apiProtocol,
          });
          setDiscoveryEndpoint(response.endpoint);
          setDiscoveredModels(normalizeDiscoveredModels(response.models));
          if (response.models.length === 0) {
            setDiscoveryError(
              'Endpoint responded, but no models were listed. You can add model IDs manually below.'
            );
          }
          return;
        } finally {
          setDiscoveringLocal(false);
        }
      }

      if (strategy.kind === 'backend-saved') {
        const response = await discoverSaved.mutateAsync(strategy.providerId);
        setDiscoveryEndpoint(response.endpoint);
        setDiscoveredModels(normalizeDiscoveredModels(response.models));
        if (response.models.length === 0) {
          setDiscoveryError(
            'Endpoint responded, but no models were listed. You can add model IDs manually below.'
          );
        }
        return;
      }

      const response = await discoverUnsaved.mutateAsync({
        baseUrl: strategy.baseUrl,
        apiProtocol: strategy.apiProtocol,
        apiKey: strategy.apiKey,
      });
      setDiscoveryEndpoint(response.endpoint);
      setDiscoveredModels(normalizeDiscoveredModels(response.models));
      if (response.models.length === 0) {
        setDiscoveryError(
          'Endpoint responded, but no models were listed. You can add model IDs manually below.'
        );
      }
    } catch (error) {
      if (isMacrodCommandUnavailable(error)) {
        setDiscoveryError(
          'Local model discovery requires an updated Macro desktop app with macrod installed. You can add model IDs manually below.'
        );
        return;
      }
      const message = discoveryErrorMessage(error);
      if (
        !isDesktopPlatform() &&
        isPrivateOrLoopbackUrl(draft().baseUrl) &&
        /not allowed|private|loopback/i.test(message)
      ) {
        setDiscoveryError(
          'Localhost and private LAN endpoints can only be probed from the Macro desktop app (or enter model IDs manually below).'
        );
        return;
      }
      setDiscoveryError(message);
    }
  };

  const addEnvRow = () => {
    updateDraft((current) => ({
      ...current,
      envRows: [
        ...current.envRows,
        { id: nextEnvRowId(), key: '', value: '', isSecret: false },
      ],
    }));
  };

  const updateEnvRow = (
    rowId: string,
    patch: Partial<Omit<ProviderEnvRow, 'id'>>
  ) => {
    updateDraft((current) => ({
      ...current,
      envRows: current.envRows.map((row) =>
        row.id === rowId ? { ...row, ...patch } : row
      ),
    }));
  };

  const removeEnvRow = (rowId: string) => {
    updateDraft((current) => ({
      ...current,
      envRows: current.envRows.filter((row) => row.id !== rowId),
    }));
  };

  const toggleRemoveSavedSecretKey = (key: string) => {
    updateDraft((current) => {
      const removed = current.removedSecretEnvKeys.includes(key);
      return {
        ...current,
        removedSecretEnvKeys: removed
          ? current.removedSecretEnvKeys.filter((item) => item !== key)
          : [...current.removedSecretEnvKeys, key],
      };
    });
  };

  const handleSubmit = async () => {
    if (props.saving) return;
    const current = draft();
    const validation = validateProviderDraft(current);
    if (Object.keys(validation).length > 0) {
      setErrors(validation);
      return;
    }

    const plainApiKey = current.apiKey.trim() || undefined;
    if (props.editing) {
      const payload = buildUpdateProviderPayload(current, props.editing);
      await props.onSave({
        mode: 'edit',
        id: props.editing.id,
        previousSlug: props.editing.slug,
        hadApiKey: props.editing.hasApiKey,
        payload,
        plainApiKey,
        clearApiKey: current.clearApiKey,
        secretEnvVars: payload.secretEnvVars,
        removeSecretEnvKeys: payload.removeSecretEnvKeys,
      });
    } else {
      const payload = buildCreateProviderPayload(current);
      await props.onSave({
        mode: 'create',
        payload,
        plainApiKey,
        secretEnvVars: payload.secretEnvVars,
      });
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !props.saving && props.onClose()}
      position="center"
      visibleScrim
      class="w-[min(640px,calc(100vw-16px))]"
    >
      <Panel
        depth={2}
        class="flex max-h-[min(88dvh,800px)] flex-col overflow-hidden rounded-xl text-ink"
      >
        <Panel.Header class="shrink-0 justify-between px-5 py-3">
          <Dialog.Title class="text-sm font-semibold">
            {isEditing()
              ? `Edit ${props.editing!.displayName}`
              : 'Add provider'}
          </Dialog.Title>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Close dialog"
            disabled={props.saving}
            onClick={props.onClose}
          >
            <XIcon class="size-4" />
          </Button>
        </Panel.Header>

        <form
          class="flex min-h-0 flex-1 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            fireAndForget(handleSubmit(), 'provider-form-save');
          }}
        >
          <Panel.Body class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-5">
            {/* Name + optional slug */}
            <div class="grid grid-cols-1 gap-4 sm:grid-cols-3">
              <div class="flex flex-col gap-1.5 sm:col-span-2">
                <label
                  for="provider-display-name"
                  class="text-xs font-medium text-ink"
                >
                  Name
                </label>
                <Input
                  id="provider-display-name"
                  size="sm"
                  autofocus
                  maxLength={120}
                  placeholder="Claude Proxy, Local Ollama, OpenRouter…"
                  value={draft().displayName}
                  onInput={(event) =>
                    updateDraft((current) => ({
                      ...current,
                      displayName: event.currentTarget.value,
                    }))
                  }
                />
                <Show when={errors().displayName}>
                  <p role="alert" class="text-xs text-failure">
                    {errors().displayName}
                  </p>
                </Show>
              </div>

              <div class="flex flex-col gap-1.5">
                <label for="provider-slug" class="text-xs font-medium text-ink">
                  Slug{' '}
                  <span class="font-normal text-ink-extra-muted">
                    (optional)
                  </span>
                </label>
                <Input
                  id="provider-slug"
                  size="sm"
                  maxLength={64}
                  placeholder="claude-proxy"
                  class="font-mono"
                  value={draft().slug}
                  onInput={(event) =>
                    updateDraft((current) => ({
                      ...current,
                      slug: event.currentTarget.value,
                    }))
                  }
                />
                <Show when={errors().slug}>
                  <p role="alert" class="text-xs text-failure">
                    {errors().slug}
                  </p>
                </Show>
              </div>
            </div>

            {/* Base URL */}
            <div class="flex flex-col gap-1.5">
              <label
                for="provider-base-url"
                class="text-xs font-medium text-ink"
              >
                Custom Provider URL{' '}
                <span class="font-normal text-ink-extra-muted">(optional)</span>
              </label>
              <Input
                id="provider-base-url"
                size="sm"
                placeholder="https://openrouter.ai/api/v1 or http://localhost:11434/v1"
                class="font-mono"
                value={draft().baseUrl}
                onInput={(event) =>
                  updateDraft((current) =>
                    applyBaseUrlChange(current, event.currentTarget.value)
                  )
                }
              />
              <Show
                when={liveUrlError()}
                fallback={
                  <p class="text-xs text-ink-extra-muted">
                    Leave blank to use the harness's built-in endpoint. Must use
                    http:// or https:// with no query string or credentials.
                  </p>
                }
              >
                {(error) => (
                  <p role="alert" class="text-xs text-failure">
                    {error()}
                  </p>
                )}
              </Show>
            </div>

            {/* API Key */}
            <div class="flex flex-col gap-1.5">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <label
                  for="provider-api-key"
                  class="text-xs font-medium text-ink"
                >
                  API Key{' '}
                  <span class="font-normal text-ink-extra-muted">
                    (write-only, stored encrypted)
                  </span>
                </label>
                <Show when={props.editing?.hasApiKey}>
                  <span class="inline-flex items-center gap-1 rounded bg-success-bg px-1.5 py-0.5 text-[11px] font-medium text-success">
                    Saved
                    <Show when={props.editing?.apiKeyHint}>
                      <span class="font-mono">{props.editing!.apiKeyHint}</span>
                    </Show>
                  </span>
                </Show>
              </div>
              <ApiKeyInput
                id="provider-api-key"
                size="sm"
                disabled={draft().clearApiKey}
                saved={Boolean(
                  props.editing?.hasApiKey && !draft().clearApiKey
                )}
                value={draft().apiKey}
                onValueChange={(value) =>
                  updateDraft((current) => ({
                    ...current,
                    apiKey: value,
                    clearApiKey: value ? false : current.clearApiKey,
                  }))
                }
              />
              <Show when={props.editing?.hasApiKey}>
                <Checkbox
                  size="sm"
                  checked={draft().clearApiKey}
                  onChange={(checked) =>
                    updateDraft((current) => ({
                      ...current,
                      clearApiKey: checked,
                      apiKey: checked ? '' : current.apiKey,
                    }))
                  }
                >
                  <Checkbox.Control />
                  <Checkbox.Label class="text-xs text-ink-muted">
                    Clear saved API key
                  </Checkbox.Label>
                </Checkbox>
              </Show>
            </div>

            {/* Harness + API Protocol */}
            <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div class="flex flex-col gap-1.5">
                <span class="text-xs font-medium text-ink">Harness</span>
                <Select
                  options={[...HARNESS_SELECT_OPTIONS]}
                  optionValue="value"
                  optionTextValue="label"
                  value={harnessOption()}
                  onChange={(selected) => {
                    if (!selected) return;
                    updateDraft((current) =>
                      applyHarnessChange(current, selected.value as HarnessType)
                    );
                  }}
                >
                  <Select.Trigger
                    aria-label="Harness"
                    class="h-9 rounded-lg px-3 text-sm text-ink"
                  >
                    <Select.Value<(typeof HARNESS_SELECT_OPTIONS)[number]>>
                      {(state) => state.selectedOption()?.label}
                    </Select.Value>
                    <Select.Icon />
                  </Select.Trigger>
                  <Select.Content portalScope="local">
                    <Select.Listbox />
                  </Select.Content>
                </Select>
                <p class="text-xs text-ink-extra-muted">
                  {harnessOption().description}
                </p>
              </div>

              <div class="flex flex-col gap-1.5">
                <span class="text-xs font-medium text-ink">API Protocol</span>
                <Select
                  options={[...API_PROTOCOL_OPTIONS]}
                  optionValue="value"
                  optionTextValue="label"
                  value={protocolOption()}
                  onChange={(selected) => {
                    if (!selected) return;
                    updateDraft((current) => ({
                      ...current,
                      apiProtocol: selected.value as ApiProtocol,
                      protocolManuallySet: true,
                    }));
                  }}
                >
                  <Select.Trigger
                    aria-label="API Protocol"
                    class="h-9 rounded-lg px-3 text-sm text-ink"
                  >
                    <Select.Value<(typeof API_PROTOCOL_OPTIONS)[number]>>
                      {(state) => state.selectedOption()?.label}
                    </Select.Value>
                    <Select.Icon />
                  </Select.Trigger>
                  <Select.Content portalScope="local">
                    <Select.Listbox />
                  </Select.Content>
                </Select>
                <p class="text-xs text-ink-extra-muted">
                  {protocolOption().description}
                </p>
              </div>
            </div>

            {/* ACP Registry agent selector when harness = acp-registry */}
            <Show when={draft().harnessType === 'acp-registry'}>
              <div class="flex flex-col gap-2 rounded-lg border border-edge-muted bg-ink/2 p-3">
                <label
                  for="provider-acp-agent-id"
                  class="text-xs font-medium text-ink"
                >
                  ACP Registry Agent ID
                </label>
                <Show when={acpAgentOptions().length > 0}>
                  <Select
                    options={acpAgentOptions()}
                    optionValue="id"
                    optionTextValue="label"
                    value={selectedAcpOption()}
                    placeholder="Choose from ACP Registry…"
                    onChange={(selected) => {
                      if (!selected) return;
                      updateDraft((current) => ({
                        ...current,
                        acpRegistryAgentId: selected.id,
                      }));
                    }}
                  >
                    <Select.Trigger
                      aria-label="Choose ACP Registry agent"
                      class="h-9 rounded-lg px-3 text-sm text-ink"
                    >
                      <Select.Value<{ id: string; label: string }>>
                        {(state) => state.selectedOption()?.label}
                      </Select.Value>
                      <Select.Icon />
                    </Select.Trigger>
                    <Select.Content portalScope="local" class="max-h-60">
                      <Select.Listbox />
                    </Select.Content>
                  </Select>
                </Show>
                <Input
                  id="provider-acp-agent-id"
                  size="sm"
                  class="font-mono"
                  placeholder="e.g. goose, cline, antigravity-acp"
                  value={draft().acpRegistryAgentId}
                  onInput={(event) =>
                    updateDraft((current) => ({
                      ...current,
                      acpRegistryAgentId: event.currentTarget.value,
                    }))
                  }
                />
                <Show when={errors().acpRegistryAgentId}>
                  <p role="alert" class="text-xs text-failure">
                    {errors().acpRegistryAgentId}
                  </p>
                </Show>
              </div>
            </Show>

            {/* Custom ACP command + args when harness = custom-acp */}
            <Show when={draft().harnessType === 'custom-acp'}>
              <div class="grid grid-cols-1 gap-3 rounded-lg border border-edge-muted bg-ink/2 p-3 sm:grid-cols-2">
                <div class="flex flex-col gap-1.5">
                  <label
                    for="provider-custom-command"
                    class="text-xs font-medium text-ink"
                  >
                    Command
                  </label>
                  <Input
                    id="provider-custom-command"
                    size="sm"
                    class="font-mono"
                    placeholder="e.g. my-acp-agent or /usr/local/bin/agent"
                    value={draft().customCommand}
                    onInput={(event) =>
                      updateDraft((current) => ({
                        ...current,
                        customCommand: event.currentTarget.value,
                      }))
                    }
                  />
                  <Show when={errors().customCommand}>
                    <p role="alert" class="text-xs text-failure">
                      {errors().customCommand}
                    </p>
                  </Show>
                </div>
                <div class="flex flex-col gap-1.5">
                  <label
                    for="provider-custom-args"
                    class="text-xs font-medium text-ink"
                  >
                    Arguments{' '}
                    <span class="font-normal text-ink-extra-muted">
                      (space or comma separated)
                    </span>
                  </label>
                  <Input
                    id="provider-custom-args"
                    size="sm"
                    class="font-mono"
                    placeholder="--acp --stdio"
                    value={draft().customArgsText}
                    onInput={(event) =>
                      updateDraft((current) => ({
                        ...current,
                        customArgsText: event.currentTarget.value,
                      }))
                    }
                  />
                </div>
              </div>
            </Show>

            {/* Models section */}
            <div class="flex flex-col gap-3 rounded-lg border border-edge-muted p-3.5">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h3 class="text-xs font-semibold text-ink">Models</h3>
                  <p class="text-xs text-ink-extra-muted">
                    Fetch models from the endpoint or add model IDs manually.
                  </p>
                </div>
                <Button
                  type="button"
                  variant="secondary"
                  size="xs"
                  disabled={
                    discovering() ||
                    !draft().baseUrl.trim() ||
                    Boolean(liveUrlError())
                  }
                  onClick={() =>
                    fireAndForget(handleDiscoverModels(), 'provider-discover')
                  }
                >
                  <Show
                    when={discovering()}
                    fallback={
                      <ArrowsClockwiseIcon class="size-3.5 shrink-0 pointer-events-none" />
                    }
                  >
                    <Spinner size="sm" decorative class="size-3.5" />
                  </Show>
                  {discovering() ? 'Fetching…' : 'Fetch models'}
                </Button>
              </div>

              <Show when={discoveryError()}>
                <p role="alert" class="text-xs text-failure">
                  {discoveryError()}
                </p>
              </Show>

              <Show when={discoveredModels().length > 0}>
                <div class="flex flex-col gap-2">
                  <div class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-ink-muted">
                    <span class="truncate font-mono">
                      Discovered {discoveredModels().length} from{' '}
                      {discoveryEndpoint()}
                    </span>
                    <div class="flex items-center gap-2">
                      <button
                        type="button"
                        class="text-accent hover:underline"
                        onClick={() =>
                          updateDraft((current) => {
                            const existing = new Set(
                              current.models.map((m) => m.id)
                            );
                            const added = discoveredModels()
                              .filter((m) => !existing.has(m.id))
                              .map((m) =>
                                m.displayName
                                  ? { id: m.id, label: m.displayName }
                                  : { id: m.id }
                              );
                            const nextModels = [...current.models, ...added];
                            return {
                              ...current,
                              models: nextModels,
                              defaultModelId:
                                current.defaultModelId ||
                                nextModels[0]?.id ||
                                '',
                            };
                          })
                        }
                      >
                        Add all
                      </button>
                    </div>
                  </div>
                  <div class="flex max-h-40 flex-wrap gap-1.5 overflow-y-auto rounded-md bg-ink/2 p-2">
                    <For each={discoveredModels()}>
                      {(model) => {
                        const included = () => selectedModelIds().has(model.id);
                        return (
                          <button
                            type="button"
                            aria-pressed={included()}
                            onClick={() =>
                              toggleModelSelection(model.id, model.displayName)
                            }
                            class={`inline-flex max-w-full items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors ${
                              included()
                                ? 'border-accent bg-accent-bg font-medium text-accent'
                                : 'border-edge-muted bg-panel text-ink-muted hover:text-ink'
                            }`}
                          >
                            <span class="truncate">
                              {model.displayName ?? model.id}
                            </span>
                          </button>
                        );
                      }}
                    </For>
                  </div>
                </div>
              </Show>

              {/* Manual model add */}
              <div class="flex flex-wrap items-center gap-2 mobile:flex-col mobile:items-stretch">
                <Input
                  size="sm"
                  class="min-w-0 flex-1 font-mono"
                  aria-label="Add model ID"
                  placeholder="Model ID (e.g. claude-sonnet-4-5)"
                  value={manualModelId()}
                  onInput={(event) =>
                    setManualModelId(event.currentTarget.value)
                  }
                  onKeyDown={(event) => {
                    if (event.key === 'Enter') {
                      event.preventDefault();
                      handleAddManualModel();
                    }
                  }}
                />
                <Input
                  size="sm"
                  class="min-w-0 flex-1"
                  aria-label="Model display label (optional)"
                  placeholder="Label (optional)"
                  value={manualModelLabel()}
                  onInput={(event) =>
                    setManualModelLabel(event.currentTarget.value)
                  }
                  onKeyDown={(event) => {
                    if (event.key === 'Enter') {
                      event.preventDefault();
                      handleAddManualModel();
                    }
                  }}
                />
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  disabled={!manualModelId().trim()}
                  onClick={handleAddManualModel}
                >
                  <PlusIcon class="size-3.5 shrink-0 pointer-events-none" />
                  Add
                </Button>
              </div>

              {/* Selected models list */}
              <Show when={draft().models.length > 0}>
                <div class="flex flex-wrap gap-1.5">
                  <For each={draft().models}>
                    {(model) => (
                      <span class="inline-flex max-w-full items-center gap-1.5 rounded-full border border-edge-muted bg-ink/3 py-0.5 pl-2.5 pr-1 text-xs text-ink">
                        <span class="truncate font-mono">{model.id}</span>
                        <Show when={model.label}>
                          <span class="truncate text-ink-muted">
                            ({model.label})
                          </span>
                        </Show>
                        <button
                          type="button"
                          aria-label={`Remove model ${model.id}`}
                          class="rounded-full p-0.5 text-ink-muted hover:bg-ink/8 hover:text-ink"
                          onClick={() => toggleModelSelection(model.id)}
                        >
                          <XIcon class="size-3" />
                        </button>
                      </span>
                    )}
                  </For>
                </div>

                {/* Default model dropdown */}
                <div class="flex flex-col gap-1.5">
                  <span class="text-xs font-medium text-ink">
                    Default model
                  </span>
                  <Select
                    options={defaultModelOptions()}
                    optionValue="id"
                    optionTextValue="label"
                    value={selectedDefaultModelOption()}
                    onChange={(selected) => {
                      updateDraft((current) => ({
                        ...current,
                        defaultModelId: selected?.id ?? '',
                      }));
                    }}
                  >
                    <Select.Trigger
                      aria-label="Default model"
                      class="h-9 rounded-lg px-3 text-sm text-ink"
                    >
                      <Select.Value<{ id: string; label: string }>>
                        {(state) => state.selectedOption()?.label}
                      </Select.Value>
                      <Select.Icon />
                    </Select.Trigger>
                    <Select.Content portalScope="local" class="max-h-56">
                      <Select.Listbox />
                    </Select.Content>
                  </Select>
                </div>
              </Show>
            </div>

            {/* Custom Environment Variables */}
            <div class="flex flex-col gap-3 rounded-lg border border-edge-muted p-3.5">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h3 class="text-xs font-semibold text-ink">
                    Environment variables
                  </h3>
                  <p class="text-xs text-ink-extra-muted">
                    Extra variables passed to the harness process. Mark
                    sensitive values as secret to encrypt them at rest.
                  </p>
                </div>
                <Button
                  type="button"
                  variant="secondary"
                  size="xs"
                  onClick={addEnvRow}
                >
                  <PlusIcon class="size-3.5 shrink-0 pointer-events-none" />
                  Add variable
                </Button>
              </div>

              {/* Existing secret env keys on Edit */}
              <Show when={(props.editing?.secretEnvKeys.length ?? 0) > 0}>
                <div class="flex flex-wrap items-center gap-1.5">
                  <span class="text-xs text-ink-muted">Saved secrets:</span>
                  <For each={props.editing!.secretEnvKeys}>
                    {(key) => {
                      const markedForRemoval = () =>
                        draft().removedSecretEnvKeys.includes(key);
                      return (
                        <Badge
                          variant={markedForRemoval() ? 'ghost' : 'secondary'}
                          size="xs"
                          class="gap-1.5 font-mono"
                        >
                          <span
                            class={
                              markedForRemoval() ? 'line-through' : undefined
                            }
                          >
                            {key}
                          </span>
                          <button
                            type="button"
                            aria-label={
                              markedForRemoval()
                                ? `Restore secret ${key}`
                                : `Remove secret ${key}`
                            }
                            class="rounded-full text-ink-muted hover:text-ink"
                            onClick={() => toggleRemoveSavedSecretKey(key)}
                          >
                            <XIcon class="size-3" />
                          </button>
                        </Badge>
                      );
                    }}
                  </For>
                </div>
              </Show>

              <Show when={draft().envRows.length > 0}>
                <div class="flex flex-col gap-2">
                  <Key each={draft().envRows} by="id">
                    {(row) => (
                      <div class="flex flex-wrap items-center gap-2 mobile:flex-col mobile:items-stretch">
                        <Input
                          size="sm"
                          class="min-w-0 flex-1 font-mono"
                          aria-label="Environment variable name"
                          placeholder="ENV_VAR_NAME"
                          value={row().key}
                          onInput={(event) =>
                            updateEnvRow(row().id, {
                              key: event.currentTarget.value,
                            })
                          }
                        />
                        <Show
                          when={row().isSecret}
                          fallback={
                            <Input
                              size="sm"
                              class="min-w-0 flex-1 font-mono"
                              aria-label="Environment variable value"
                              placeholder="Value"
                              value={row().value}
                              onInput={(event) =>
                                updateEnvRow(row().id, {
                                  value: event.currentTarget.value,
                                })
                              }
                            />
                          }
                        >
                          <SecretInput
                            size="sm"
                            autocomplete="off"
                            class="min-w-0 flex-1"
                            aria-label="Secret environment variable value"
                            placeholder="Secret value"
                            value={row().value}
                            onValueChange={(value) =>
                              updateEnvRow(row().id, { value })
                            }
                          />
                        </Show>
                        <div class="flex shrink-0 items-center justify-between gap-2">
                          <Checkbox
                            size="sm"
                            checked={row().isSecret}
                            onChange={(checked) =>
                              updateEnvRow(row().id, { isSecret: checked })
                            }
                          >
                            <Checkbox.Control />
                            <Checkbox.Label class="text-xs text-ink-muted">
                              Secret
                            </Checkbox.Label>
                          </Checkbox>
                          <Button
                            type="button"
                            variant="ghost"
                            size="icon-xs"
                            aria-label="Remove environment variable"
                            onClick={() => removeEnvRow(row().id)}
                          >
                            <TrashIcon class="size-3.5 text-ink-muted" />
                          </Button>
                        </div>
                      </div>
                    )}
                  </Key>
                </div>
              </Show>

              <Show when={errors().envVars}>
                <p role="alert" class="text-xs text-failure">
                  {errors().envVars}
                </p>
              </Show>
            </div>

            {/* Flags: Default for Workspace AI + Enabled */}
            <div class="flex flex-col gap-2.5">
              <Checkbox
                size="sm"
                checked={draft().isDefaultForWorkspaceAi}
                onChange={(checked) =>
                  updateDraft((current) => ({
                    ...current,
                    isDefaultForWorkspaceAi: checked,
                  }))
                }
              >
                <Checkbox.Control />
                <Checkbox.Label class="text-sm text-ink">
                  Default for Macro Workspace AI
                </Checkbox.Label>
              </Checkbox>
              <Checkbox
                size="sm"
                checked={draft().enabled}
                onChange={(checked) =>
                  updateDraft((current) => ({
                    ...current,
                    enabled: checked,
                  }))
                }
              >
                <Checkbox.Control />
                <Checkbox.Label class="text-sm text-ink">
                  Enabled
                </Checkbox.Label>
              </Checkbox>
            </div>
          </Panel.Body>

          <Panel.Footer class="shrink-0 justify-end gap-2 px-5 py-3">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={props.saving}
              onClick={props.onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              disabled={props.saving}
            >
              {props.saving
                ? 'Saving…'
                : isEditing()
                  ? 'Save changes'
                  : 'Add provider'}
            </Button>
          </Panel.Footer>
        </form>
      </Panel>
    </Dialog>
  );
}
