import { useCodexAgentsAccess } from '@core/codex/flag';
import { toast } from '@core/component/Toast/Toast';
import { MACRO_HARNESS_NAME } from '@core/constant/macroAgent';
import { fireAndForget } from '@core/util/fireAndForget';
import { isDesktopPlatform } from '@core/util/platform';
import { ThrownResultError, thrownResultErrorHasCode } from '@core/util/result';
import HardDrivesIcon from '@icon/system/regular/hard-drives.svg';
import PlusIcon from '@icon/system/regular/plus.svg';
import CursorIcon from '@icon/wide-cursor-ide.svg';
import {
  isMacrodCommandUnavailable,
  type MacrodDetectedAgentsResponse,
  type MacrodProviderSummary,
  type MacrodRegistryListOutput,
  macrodAcpRegistryInstall,
  macrodAcpRegistryList,
  macrodDetectAgents,
  macrodProvidersList,
  macrodProvidersSync,
  macrodSupport,
} from '@macro/tauri/macrod';
import {
  useCursorApiKeyStatusQuery,
  useDisconnectCursorApiKey,
  useSaveCursorApiKey,
} from '@queries/auth/cursor-api-key';
import {
  BUILT_IN_HARNESSES_FALLBACK,
  useAcpRegistryQuery,
  useCreateProviderMutation,
  useDeleteProviderMutation,
  useProvidersQuery,
  useUpdateProviderMutation,
} from '@queries/auth/providers';
import {
  invalidateHarnesses,
  useDeleteHarnessMutation,
  useHarnessesQuery,
  usePatchHarnessMutation,
} from '@queries/harnesses/harnesses';
import { isTeamAgentComputer } from '@queries/harnesses/runnable';
import { useIsTeamOwner } from '@queries/team/teams';
import type {
  BuiltInHarnessDescriptor,
  ProviderInstanceView,
} from '@service-auth/providers-types';
import type { Harness as RegisteredHarness } from '@service-storage/client';
import { useSearchParams } from '@solidjs/router';
import { ApiKeyInput, Button, confirmDialog, Dialog, Input, Panel } from '@ui';
import {
  createEffect,
  createMemo,
  createSignal,
  on,
  onMount,
  Show,
} from 'solid-js';
import { CodexHarness } from './codex/views/CodexHarness';
import {
  ConnectedRuntimesSection,
  MachineSection,
} from './components/connected-runtimes-section';
import { CursorDefaultModel } from './components/cursor-default-model';
import { PendingRequestsSection } from './components/pending-requests-section';
import { SettingsSearchTarget } from './components/settings-search-target';
import { TeammateRuntimesSection } from './components/teammate-runtimes-section';
import {
  COMPUTER_SETUP_PARAM,
  parseComputerSetupParam,
  requestComputerSetup,
} from './computers/primitives/setup-request';
import { useTeamComputers } from './computers/primitives/team-computers';
import { GetComputerEntry } from './computers/views/get-computer-entry';
import { MacroComputers } from './computers/views/MacroComputers';
import {
  CURSOR_KEY_FORMAT_ERROR,
  CURSOR_KEY_PREFIX,
  isCursorApiKey,
} from './core/cursor-api-key';
import { HarnessIcon } from './integration-ui';
import { SettingsCard, SettingsPage } from './primitives';
import { AcpRegistrySection } from './providers/components/AcpRegistrySection';
import { BuiltInHarnessesSection } from './providers/components/BuiltInHarnessesSection';
import {
  ProviderFormDialog,
  type ProviderSaveResult,
} from './providers/components/ProviderFormDialog';
import { SavedProvidersSection } from './providers/components/SavedProvidersSection';
import {
  buildMacrodSyncPayload,
  type MergedAcpRegistryAgent,
  mergeAcpRegistryCatalog,
  type ProviderFormPreset,
  upsertProviderInstance,
} from './providers/core/provider-form';
import { RuntimePairingPage } from './RuntimePairingPage';
import {
  consumeRuntimeShareRequest,
  runtimeShareRequest,
} from './runtimeSettingsState';

function failureMessage(error: unknown, fallback: string): string {
  if (error instanceof ThrownResultError && error.message) return error.message;
  if (error instanceof Error && error.message) return error.message;
  if (typeof error === 'string' && error) return error;
  return fallback;
}

type ProviderDialogState =
  | { mode: 'create'; preset: ProviderFormPreset }
  | { mode: 'edit'; instance: ProviderInstanceView };

/** Settings -> Providers UI for AI providers, local CLI harnesses, ACP Registry, and connected machines. */
export function Harness(
  props: { onBack?: () => void; backLabel?: string } = {}
) {
  const canUseCodex = useCodexAgentsAccess();
  const [cursorApiKey, setCursorApiKey] = createSignal('');
  const cursorStatus = useCursorApiKeyStatusQuery();
  const saveCursorApiKey = useSaveCursorApiKey();
  const disconnectCursor = useDisconnectCursorApiKey();
  const cursorRegistered = () =>
    cursorStatus.isSuccess ? cursorStatus.data.registered : false;

  const providersQuery = useProvidersQuery();
  const acpRegistryQuery = useAcpRegistryQuery();
  const createProvider = useCreateProviderMutation();
  const updateProvider = useUpdateProviderMutation();
  const deleteProvider = useDeleteProviderMutation();

  const builtInHarnesses = createMemo<BuiltInHarnessDescriptor[]>(() => {
    const list = providersQuery.data?.builtInHarnesses;
    return list && list.length > 0 ? list : BUILT_IN_HARNESSES_FALLBACK;
  });
  const providersLoaded = () =>
    providersQuery.isSuccess && !providersQuery.isPlaceholderData;
  const providerInstances = createMemo<ProviderInstanceView[]>(() =>
    providersLoaded() ? (providersQuery.data?.instances ?? []) : []
  );

  // Desktop-only local macrod state (agent detection + ACP Registry install status).
  const [macrodAvailable, setMacrodAvailable] = createSignal(false);
  const [detectedAgents, setDetectedAgents] =
    createSignal<MacrodDetectedAgentsResponse>();
  const [detectingAgents, setDetectingAgents] = createSignal(false);
  const [detectError, setDetectError] = createSignal<string>();
  const [desktopRegistry, setDesktopRegistry] =
    createSignal<MacrodRegistryListOutput>();
  const [loadingDesktopRegistry, setLoadingDesktopRegistry] =
    createSignal(false);
  const [installingAgentId, setInstallingAgentId] = createSignal<string>();

  const [providerDialog, setProviderDialog] =
    createSignal<ProviderDialogState>();
  const [busyProviderId, setBusyProviderId] = createSignal<string>();

  const mergedAcpRegistry = createMemo(() =>
    mergeAcpRegistryCatalog(acpRegistryQuery.data, desktopRegistry())
  );

  const harnessesQuery = useHarnessesQuery();
  const harnesses = () => (harnessesQuery.isSuccess ? harnessesQuery.data : []);
  const teamComputers = useTeamComputers();
  const computerHarnessIds = () =>
    new Set(
      teamComputers
        .computers()
        .flatMap((computer) => (computer.harnessId ? [computer.harnessId] : []))
    );
  const isTeamOwner = useIsTeamOwner();
  const deleteHarnessMutation = useDeleteHarnessMutation();
  const [pairingDialog, setPairingDialog] = createSignal<
    | {
        initialCode?: string;
      }
    | undefined
  >(undefined);
  const closePairing = () => {
    setPairingDialog(undefined);
  };
  const [removingHarness, setRemovingHarness] =
    createSignal<RegisteredHarness>();
  const [renamingHarness, setRenamingHarness] =
    createSignal<RegisteredHarness>();
  const [searchParams, setSearchParams] = useSearchParams();

  // The runtime the page points out, and the one whose Share menu is open.
  const [highlight, setHighlight] = createSignal<{ target: string }>();
  const [sharing, setSharing] = createSignal<string>();
  const [buyingComputer, setBuyingComputer] = createSignal(false);

  const refreshLocalDetection = async () => {
    if (!isDesktopPlatform() || detectingAgents()) return;
    setDetectingAgents(true);
    setDetectError(undefined);
    try {
      const response = await macrodDetectAgents();
      setDetectedAgents(response);
    } catch (error) {
      if (!isMacrodCommandUnavailable(error)) {
        setDetectError(
          failureMessage(error, 'Could not inspect locally installed CLIs.')
        );
      }
    } finally {
      setDetectingAgents(false);
    }
  };

  const refreshDesktopRegistry = async () => {
    if (!isDesktopPlatform()) return;
    setLoadingDesktopRegistry(true);
    try {
      const response = await macrodAcpRegistryList();
      setDesktopRegistry(response);
    } catch {
      // Backend ACP Registry catalog remains available as fallback.
    } finally {
      setLoadingDesktopRegistry(false);
    }
  };

  /**
   * Best-effort sync to local `macrod` without wiping untouched local API keys
   * or saved secret env vars, skipped whenever the provider list has not loaded
   * cleanly so an unloaded/errored empty list can never overwrite `macrod.toml`.
   */
  const syncLocalMacrodProviders = async (
    nextInstances: readonly ProviderInstanceView[],
    options: {
      updatedSlug?: string;
      previousSlug?: string;
      apiKey?: string;
      clearApiKey?: boolean;
      secretEnvVars?: Record<string, string>;
      removeSecretEnvKeys?: readonly string[];
    } = {}
  ) => {
    if (!isDesktopPlatform() || !macrodAvailable() || !providersLoaded())
      return;
    try {
      let existingActiveProvider: string | null = null;
      let existingLocalProviders: MacrodProviderSummary[] = [];
      try {
        const local = await macrodProvidersList();
        existingActiveProvider = local.active_provider;
        existingLocalProviders = local.providers;
      } catch {
        // Fresh machine without macrod.toml yet.
      }
      const payload = buildMacrodSyncPayload(nextInstances, {
        ...options,
        existingActiveProvider,
        existingLocalProviders,
      });
      await macrodProvidersSync(payload);
    } catch (error) {
      if (isMacrodCommandUnavailable(error)) return;
      console.warn('[providers] Local macrod provider sync failed:', error);
      toast.alert(
        failureMessage(
          error,
          'Saved to Macro, but local desktop provider sync failed.'
        )
      );
    }
  };

  // Opened from an access-request notification: point out that runtime and,
  // for a request, open its Share menu, where the request waits.
  createEffect(
    on(runtimeShareRequest, (request) => {
      if (!request) return;
      setHighlight({ target: `runtime-${request.harnessId}` });
      if (request.share) setSharing(request.harnessId);
      consumeRuntimeShareRequest(request.id);
    })
  );

  onMount(() => {
    const pair = searchParams.pair;
    if (typeof pair === 'string' && pair.length > 0) {
      setPairingDialog({ initialCode: pair });
      setSearchParams({ pair: undefined }, { replace: true });
    }
    // A computer setup notification's link, opened cold.
    const computerId = parseComputerSetupParam(
      searchParams[COMPUTER_SETUP_PARAM]
    );
    if (computerId) {
      requestComputerSetup(computerId);
      setSearchParams({ [COMPUTER_SETUP_PARAM]: undefined }, { replace: true });
    }
    if (isDesktopPlatform()) {
      fireAndForget(
        (async () => {
          const support = await macrodSupport();
          setMacrodAvailable(support.supported);
          if (!support.supported) return;
          await Promise.all([
            refreshLocalDetection(),
            refreshDesktopRegistry(),
          ]);
        })(),
        'providers-desktop-init'
      );
    }
  });

  const handleSaveProvider = async (result: ProviderSaveResult) => {
    try {
      if (result.mode === 'create') {
        const created = await createProvider.mutateAsync(result.payload);
        setProviderDialog(undefined);
        toast.success(`${created.displayName} added`);
        const nextList = upsertProviderInstance(providerInstances(), created);
        fireAndForget(
          syncLocalMacrodProviders(nextList, {
            updatedSlug: created.slug,
            apiKey: result.plainApiKey,
            secretEnvVars: result.secretEnvVars,
          }),
          'providers-macrod-sync'
        );
      } else {
        const updated = await updateProvider.mutateAsync({
          id: result.id,
          input: result.payload,
        });
        setProviderDialog(undefined);
        toast.success(`${updated.displayName} updated`);
        const slugRenamed = result.previousSlug !== updated.slug;
        if (
          slugRenamed &&
          result.hadApiKey &&
          !result.clearApiKey &&
          !result.plainApiKey &&
          isDesktopPlatform() &&
          macrodAvailable()
        ) {
          toast.alert(
            'Slug changed — re-enter your API key if local desktop agents need it on this machine.'
          );
        }
        const nextList = upsertProviderInstance(providerInstances(), updated);
        fireAndForget(
          syncLocalMacrodProviders(nextList, {
            updatedSlug: updated.slug,
            previousSlug: result.previousSlug,
            apiKey: result.plainApiKey,
            clearApiKey: result.clearApiKey,
            secretEnvVars: result.secretEnvVars,
            removeSecretEnvKeys: result.removeSecretEnvKeys,
          }),
          'providers-macrod-sync'
        );
      }
    } catch (error) {
      toast.failure(failureMessage(error, 'Failed to save provider'));
    }
  };

  const handleToggleProviderEnabled = async (
    instance: ProviderInstanceView,
    enabled: boolean
  ) => {
    if (busyProviderId()) return;
    setBusyProviderId(instance.id);
    try {
      const updated = await updateProvider.mutateAsync({
        id: instance.id,
        input: { enabled },
      });
      toast.success(
        enabled
          ? `${updated.displayName} enabled`
          : `${updated.displayName} disabled`
      );
      const nextList = upsertProviderInstance(providerInstances(), updated);
      fireAndForget(
        syncLocalMacrodProviders(nextList),
        'providers-macrod-sync'
      );
    } catch (error) {
      toast.failure(failureMessage(error, 'Failed to update provider'));
    } finally {
      setBusyProviderId(undefined);
    }
  };

  const handleSetDefaultProvider = async (instance: ProviderInstanceView) => {
    if (busyProviderId()) return;
    setBusyProviderId(instance.id);
    try {
      const updated = await updateProvider.mutateAsync({
        id: instance.id,
        input: { isDefaultForWorkspaceAi: true },
      });
      toast.success(`${updated.displayName} set as Workspace AI default`);
    } catch (error) {
      toast.failure(failureMessage(error, 'Failed to update default provider'));
    } finally {
      setBusyProviderId(undefined);
    }
  };

  const handleDeleteProvider = async (instance: ProviderInstanceView) => {
    if (busyProviderId()) return;
    const confirmed = await confirmDialog({
      title: `Delete ${instance.displayName}?`,
      body: 'Remove this provider configuration and its encrypted credentials from Macro? Agents using it will need another provider selected.',
      confirmLabel: 'Delete',
      tone: 'danger',
    });
    if (!confirmed || busyProviderId()) return;
    setBusyProviderId(instance.id);
    try {
      await deleteProvider.mutateAsync(instance.id);
      toast.success(`${instance.displayName} deleted`);
      const nextList = providerInstances().filter(
        (item) => item.id !== instance.id && item.slug !== instance.slug
      );
      fireAndForget(
        syncLocalMacrodProviders(nextList),
        'providers-macrod-sync'
      );
    } catch (error) {
      if (thrownResultErrorHasCode(error, 'NOT_FOUND')) {
        return;
      }
      toast.failure(failureMessage(error, 'Failed to delete provider'));
    } finally {
      setBusyProviderId(undefined);
    }
  };

  const handleInstallAcpAgent = async (agent: MergedAcpRegistryAgent) => {
    if (!isDesktopPlatform() || installingAgentId()) return;
    setInstallingAgentId(agent.id);
    try {
      await macrodAcpRegistryInstall(agent.id);
      toast.success(`${agent.name} installed`);
      await refreshDesktopRegistry();
    } catch (error) {
      toast.failure(failureMessage(error, `Failed to install ${agent.name}`));
    } finally {
      setInstallingAgentId(undefined);
    }
  };

  // Set synchronously, before the mutation's own pending state renders, so a
  // second click cannot send a second DELETE for a row that is already gone.
  const [removing, setRemoving] = createSignal(false);
  const removeHarness = async () => {
    const current = removingHarness();
    if (!current || removing()) return;
    setRemoving(true);
    try {
      await deleteHarnessMutation.mutateAsync({ harnessId: current.id });
      setRemovingHarness(undefined);
      toast.success('Machine removed');
    } catch (error) {
      if (thrownResultErrorHasCode(error, 'NOT_FOUND')) {
        // Already gone, e.g. removed elsewhere: the list just needs to catch up.
        setRemovingHarness(undefined);
        fireAndForget(invalidateHarnesses(), 'harness-settings');
        return;
      }
      toast.failure(failureMessage(error, 'Failed to remove machine'));
    } finally {
      setRemoving(false);
    }
  };

  const handleSaveCursorApiKey = async () => {
    const apiKey = cursorApiKey().trim();
    if (!isCursorApiKey(apiKey)) {
      toast.failure(CURSOR_KEY_FORMAT_ERROR);
      return;
    }

    try {
      await saveCursorApiKey.mutateAsync(apiKey);
      setCursorApiKey('');
      toast.success('Cursor connected');
    } catch (error) {
      toast.failure(
        failureMessage(error, 'Failed to save your Cursor API key')
      );
    }
  };

  const handleDisconnectCursor = async () => {
    if (disconnectCursor.isPending) return;
    const confirmed = await confirmDialog({
      title: 'Disconnect Cursor?',
      body: "Remove your Cursor connection from Macro? This removes Macro's copy of the API key but does not revoke it in Cursor.",
      confirmLabel: 'Disconnect',
      tone: 'danger',
    });
    if (!confirmed || disconnectCursor.isPending) return;
    try {
      await disconnectCursor.mutateAsync();
      setCursorApiKey('');
      toast.success('Cursor disconnected');
    } catch (error) {
      toast.failure(failureMessage(error, 'Failed to disconnect Cursor'));
    }
  };

  const cursorSection = () => (
    <MachineSection aria-label="Cursor">
      <HarnessIcon>
        <CursorIcon />
      </HarnessIcon>
      <div class="min-w-0 flex-1">
        <div class="flex min-h-5 items-start justify-between gap-3">
          <h2 class="min-w-0 text-sm/5 font-medium text-ink">Cursor</h2>
          <Show when={cursorRegistered()}>
            <span class="inline-flex h-5 shrink-0 items-center whitespace-nowrap rounded-md bg-success-bg px-2 text-[11px]/none font-medium text-success">
              Connected
            </span>
          </Show>
        </div>
        <p class="mt-1 text-sm text-ink-muted">
          Bring your own Cursor subscription to Macro. Manage Cursor Cloud
          sessions directly in the app.
        </p>

        <Show
          when={cursorStatus.isSuccess && !cursorStatus.isPlaceholderData}
          fallback={
            <p class="mt-4 text-xs text-ink-muted">
              {cursorStatus.isError
                ? 'Could not load your Cursor connection. Try refreshing this page.'
                : 'Loading…'}
            </p>
          }
        >
          <Show
            when={cursorRegistered()}
            fallback={
              <div class="mt-4 flex flex-col gap-1.5">
                <label for="cursor-harness-api-key" class="text-xs text-ink">
                  API key
                </label>
                <div class="flex items-center gap-2 mobile:flex-col mobile:items-stretch">
                  <ApiKeyInput
                    id="cursor-harness-api-key"
                    class="flex-1"
                    size="sm"
                    prefix={CURSOR_KEY_PREFIX}
                    value={cursorApiKey()}
                    onValueChange={setCursorApiKey}
                    onSubmit={() =>
                      fireAndForget(handleSaveCursorApiKey(), 'cursor-connect')
                    }
                  />
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    disabled={
                      cursorApiKey().trim().length === 0 ||
                      saveCursorApiKey.isPending
                    }
                    onClick={handleSaveCursorApiKey}
                  >
                    Save
                  </Button>
                </div>
                <p class="text-xs text-ink-extra-muted">
                  Create an API key in Cursor and paste it here. Macro stores it
                  encrypted.
                </p>
              </div>
            }
          >
            <div class="mt-4 flex flex-col gap-3">
              <div class="flex w-full max-w-60 flex-col gap-1.5">
                <span class="text-xs font-medium text-ink">Default model</span>
                <CursorDefaultModel />
              </div>
              <p class="text-xs text-ink-extra-muted">
                The model new `@cursor` sessions start on. Recommended models
                stay up top; everything else is behind More models.
              </p>
            </div>

            <div class="mt-4 flex flex-wrap items-center justify-between gap-3">
              <p class="flex-1 basis-56 text-xs text-ink-extra-muted">
                Disconnecting removes Macro's copy of the key but does not
                revoke it in Cursor.
              </p>
              <Button
                type="button"
                variant="danger"
                size="sm"
                class="shrink-0"
                disabled={disconnectCursor.isPending}
                onClick={handleDisconnectCursor}
              >
                Disconnect
              </Button>
            </div>
          </Show>
        </Show>
      </div>
    </MachineSection>
  );

  return (
    <>
      <Show when={!pairingDialog()}>
        <SettingsSearchTarget result={highlight()}>
          <SettingsPage
            title="Providers"
            description="Connect local CLI harnesses, ACP Registry agents, and custom provider endpoints for agents and Macro AI."
            onBack={props.onBack}
            backLabel={props.backLabel ?? 'Agents'}
            actions={
              <div class="flex flex-wrap items-center gap-2">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() =>
                    setProviderDialog({
                      mode: 'create',
                      preset: { kind: 'custom' },
                    })
                  }
                >
                  <PlusIcon class="size-3 touch:size-6 shrink-0 pointer-events-none" />
                  Add provider
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => setPairingDialog({})}
                >
                  <PlusIcon class="size-3 touch:size-6 shrink-0 pointer-events-none" />
                  New machine
                </Button>
              </div>
            }
          >
            <SavedProvidersSection
              instances={providerInstances()}
              loading={
                providersQuery.isPending || providersQuery.isPlaceholderData
              }
              error={providersQuery.isError}
              busyId={busyProviderId()}
              onAdd={() =>
                setProviderDialog({
                  mode: 'create',
                  preset: { kind: 'custom' },
                })
              }
              onEdit={(instance) =>
                setProviderDialog({ mode: 'edit', instance })
              }
              onToggleEnabled={(instance, enabled) =>
                fireAndForget(
                  handleToggleProviderEnabled(instance, enabled),
                  'providers-settings'
                )
              }
              onSetDefault={(instance) =>
                fireAndForget(
                  handleSetDefaultProvider(instance),
                  'providers-settings'
                )
              }
              onDelete={(instance) =>
                fireAndForget(
                  handleDeleteProvider(instance),
                  'providers-settings'
                )
              }
            />

            <BuiltInHarnessesSection
              harnesses={builtInHarnesses()}
              detected={detectedAgents()}
              detecting={detectingAgents()}
              detectError={detectError()}
              onRefreshDetection={() =>
                fireAndForget(refreshLocalDetection(), 'providers-detect')
              }
              onAddCustomInstance={(harness) =>
                setProviderDialog({
                  mode: 'create',
                  preset: { kind: 'builtin', harness },
                })
              }
              cursorSection={cursorSection()}
              codexSection={
                <Show when={canUseCodex()}>
                  <CodexHarness />
                </Show>
              }
            />

            <AcpRegistrySection
              agents={mergedAcpRegistry()}
              loading={
                loadingDesktopRegistry() ||
                (acpRegistryQuery.isPlaceholderData &&
                  acpRegistryQuery.isFetching)
              }
              installingAgentId={installingAgentId()}
              onInstall={
                macrodAvailable()
                  ? (agent) =>
                      fireAndForget(
                        handleInstallAcpAgent(agent),
                        'providers-acp-install'
                      )
                  : undefined
              }
              onAddProvider={(agent) =>
                setProviderDialog({
                  mode: 'create',
                  preset: {
                    kind: 'acp-registry',
                    agent: { id: agent.id, name: agent.name },
                  },
                })
              }
            />

            <GetComputerEntry onGet={() => setBuyingComputer(true)} />
            <PendingRequestsSection />
            <ConnectedRuntimesSection
              harnesses={
                harnessesQuery.isSuccess
                  ? harnessesQuery.data.filter(
                      // A Macro computer is listed once, under Macro computers;
                      // with that section off it stays an ordinary machine.
                      // An agent teammate's computer is never one: people
                      // message the agent instead.
                      (harness) =>
                        harness.access === 'owner' &&
                        !isTeamAgentComputer(harness) &&
                        !(
                          teamComputers.enabled() &&
                          (harness.computer_id ||
                            computerHarnessIds().has(harness.id))
                        )
                    )
                  : []
              }
              error={harnessesQuery.isError}
              onRename={setRenamingHarness}
              onRemove={setRemovingHarness}
              sharing={sharing()}
              onSharingChange={setSharing}
            />
            <TeammateRuntimesSection
              canRemoveShared={isTeamOwner()}
              onRemove={setRemovingHarness}
            />
            <MacroComputers
              harnesses={harnesses()}
              buying={buyingComputer()}
              onBuyingChange={setBuyingComputer}
            />

            <div>
              <h2 class="mb-3 px-6 text-sm font-semibold text-ink">
                Built-in machines
              </h2>
              <SettingsCard inset="wide">
                <MachineSection>
                  <HarnessIcon>
                    <HardDrivesIcon />
                  </HarnessIcon>
                  <div class="min-w-0 flex-1">
                    <div class="flex min-h-5 items-start justify-between gap-3">
                      <h2 class="min-w-0 text-sm/5 font-medium text-ink">
                        {MACRO_HARNESS_NAME}
                      </h2>
                      <span class="inline-flex h-5 shrink-0 items-center whitespace-nowrap rounded-md bg-success-bg px-2 text-[11px]/none font-medium text-success">
                        Built in
                      </span>
                    </div>
                    <p class="mt-1 text-sm text-ink-muted">
                      Macro in house fast and powerful agent. Uses official
                      Macro tools and MCPs to get the job done.
                    </p>
                  </div>
                </MachineSection>
              </SettingsCard>
            </div>
          </SettingsPage>
        </SettingsSearchTarget>
      </Show>

      <Show when={providerDialog()} keyed>
        {(dialog) => (
          <ProviderFormDialog
            editing={dialog.mode === 'edit' ? dialog.instance : undefined}
            preset={dialog.mode === 'create' ? dialog.preset : undefined}
            acpRegistryAgents={mergedAcpRegistry()}
            saving={createProvider.isPending || updateProvider.isPending}
            onClose={() => setProviderDialog(undefined)}
            onSave={handleSaveProvider}
          />
        )}
      </Show>

      <Show when={pairingDialog()} keyed>
        {(dialog) => (
          <RuntimePairingPage
            initialCode={dialog.initialCode}
            onClose={closePairing}
          />
        )}
      </Show>
      <Show when={renamingHarness()} keyed>
        {(harness) => (
          <HarnessRenameDialog
            harness={harness}
            onClose={() => setRenamingHarness(undefined)}
          />
        )}
      </Show>
      <Show when={removingHarness()} keyed>
        {(harness) => (
          <HarnessRemoveDialog
            harnessName={harness.name}
            pending={removing() || deleteHarnessMutation.isPending}
            onClose={() => setRemovingHarness(undefined)}
            onConfirm={() => fireAndForget(removeHarness(), 'harness-settings')}
          />
        )}
      </Show>
    </>
  );
}

function HarnessRenameDialog(props: {
  harness: RegisteredHarness;
  onClose: () => void;
}) {
  const patchHarness = usePatchHarnessMutation();
  const [name, setName] = createSignal(props.harness.name);
  const canSave = () =>
    !patchHarness.isPending &&
    name().trim().length > 0 &&
    name().trim() !== props.harness.name;

  const save = async () => {
    if (!canSave()) return;
    try {
      await patchHarness.mutateAsync({
        harnessId: props.harness.id,
        name: name().trim(),
      });
      props.onClose();
    } catch (error) {
      toast.failure(failureMessage(error, 'Failed to rename machine'));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) =>
        !open && !patchHarness.isPending && props.onClose()
      }
      position="center"
      visibleScrim
      class="w-[min(480px,calc(100vw-16px))]"
    >
      <Panel depth={2} class="rounded-xl text-ink">
        <Panel.Header class="px-5 py-3">
          <Dialog.Title class="text-sm font-semibold">
            Rename machine
          </Dialog.Title>
        </Panel.Header>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            fireAndForget(save(), 'harness-settings');
          }}
        >
          <Panel.Body class="flex flex-col gap-1.5 p-5">
            <label for="harness-rename" class="text-xs font-medium text-ink">
              Name
            </label>
            <Input
              id="harness-rename"
              size="sm"
              autofocus
              maxLength={100}
              value={name()}
              onInput={(event) => setName(event.currentTarget.value)}
            />
          </Panel.Body>
          <Panel.Footer class="justify-end gap-2 px-5 py-3">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={patchHarness.isPending}
              onClick={props.onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              variant="secondary"
              size="sm"
              disabled={!canSave()}
            >
              {patchHarness.isPending ? 'Saving…' : 'Save'}
            </Button>
          </Panel.Footer>
        </form>
      </Panel>
    </Dialog>
  );
}

function HarnessRemoveDialog(props: {
  harnessName: string;
  pending: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !props.pending && props.onClose()}
      position="center"
      visibleScrim
      class="w-[min(480px,calc(100vw-16px))]"
    >
      <Panel depth={2} class="rounded-xl text-ink">
        <Panel.Header class="px-5 py-3">
          <Dialog.Title class="text-sm font-semibold">
            Remove {props.harnessName}?
          </Dialog.Title>
        </Panel.Header>
        <Panel.Body class="p-5">
          <Dialog.Description class="text-sm leading-5 text-ink-muted">
            Agents using this machine will stop running until it's reconnected.
            macrod on it will need to pair again.
          </Dialog.Description>
        </Panel.Body>
        <Panel.Footer class="justify-end gap-2 px-5 py-3">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={props.pending}
            onClick={props.onClose}
          >
            Cancel
          </Button>
          <Button
            type="button"
            variant="secondary"
            size="sm"
            disabled={props.pending}
            onClick={props.onConfirm}
          >
            {props.pending ? 'Removing…' : 'Remove machine'}
          </Button>
        </Panel.Footer>
      </Panel>
    </Dialog>
  );
}
