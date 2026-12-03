import { isDesktopPlatform } from '@core/util/platform';
import type { ApiProtocol, HarnessKind } from '@service-auth/providers-types';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

/**
 * Bridge to the bundled macrod daemon supervised by the desktop app's main
 * process: status, local CLI harness detection, ACP Registry listing/install,
 * local provider config sync, and loopback/LAN model discovery.
 *
 * Desktop only: callers gate on `isDesktopPlatform()` (and every wrapper
 * guards itself too, returning graceful errors on web or older desktop
 * binaries that do not register newer commands).
 */

export type MacrodPhase =
  | 'stopped'
  | 'starting'
  | 'installing-adapter'
  | 'pairing'
  | 'running'
  | 'error';

/**
 * The part of the daemon snapshot the main process folds service events into
 * that the web reads: whether it is pairing, and with which code.
 */
export type MacrodStatus = {
  phase: MacrodPhase;
  /** Open pairing code awaiting approval, `XXXX-XXXX`. */
  pairingCode: string | null;
};

/** Whether this desktop build bundles `macrod` and its suggested workspace. */
export type MacrodSupport = {
  supported: boolean;
  defaultWorkspace: string | null;
};

/** One installed agent reported by `macrod detect-agents`. */
export type MacrodDetectedAgent = {
  id: string;
  name: string;
  note: string | null;
  needs_install: boolean;
};

/** Per-preset diagnostic reported by `macrod detect-agents`. */
export type MacrodPresetDiagnostic = {
  id: string;
  name: string;
  installed: boolean;
  missing: string[];
  binary_path: string | null;
  note: string | null;
  needs_install: boolean;
  is_default: boolean;
  supports_custom_provider: boolean;
  launch_command: string;
  launch_args: string[];
};

/** JSON output of `macrod detect-agents`. */
export type MacrodDetectedAgentsResponse = {
  agents: MacrodDetectedAgent[];
  all_presets?: MacrodPresetDiagnostic[];
};

/** One ACP Registry entry decorated with local install status from `macrod`. */
export type MacrodRegistryAgentStatus = {
  id: string;
  name: string;
  version: string;
  description: string | null;
  repository: string | null;
  website: string | null;
  icon: string | null;
  license: string | null;
  distributions: string[];
  installed: boolean;
  installed_version: string | null;
  install_dir: string | null;
  command: string | null;
  args: string[];
};

/** JSON output of `macrod registry list`. */
export type MacrodRegistryListOutput = {
  version: string;
  agents: MacrodRegistryAgentStatus[];
};

/** JSON receipt returned by `macrod registry install`. */
export type MacrodInstalledRegistryAgent = {
  id: string;
  version: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  install_dir: string;
};

/** Redacted view of one local `[[providers]]` entry from `macrod providers list`. */
export type MacrodProviderSummary = {
  id: string;
  display_name: string;
  harness: HarnessKind;
  api_protocol: ApiProtocol;
  base_url: string | null;
  has_api_key: boolean;
  api_key_preview: string | null;
  env_vars: Record<string, string>;
  models: string[];
  default_model: string | null;
  enabled: boolean;
};

/** JSON output of `macrod providers list` and `macrod providers set`. */
export type MacrodProvidersListOutput = {
  active_provider: string | null;
  providers: MacrodProviderSummary[];
};

/**
 * Input entry accepted by `macrod providers set` over stdin.
 *
 * Leaving `apiKey` undefined preserves an existing provider's stored key in
 * `macrod.toml`; passing `clearApiKey: true` clears it.
 */
export type MacrodProviderSyncEntry = {
  id: string;
  displayName: string;
  harness?: HarnessKind;
  apiProtocol?: ApiProtocol;
  baseUrl?: string | null;
  apiKey?: string;
  clearApiKey?: boolean;
  envVars?: Record<string, string>;
  models?: string[];
  defaultModel?: string | null;
  enabled?: boolean;
};

/** Stdin JSON payload accepted by `macrod providers set`. */
export type MacrodProvidersSyncPayload =
  | {
      activeProvider?: string | null;
      providers: MacrodProviderSyncEntry[];
    }
  | MacrodProviderSyncEntry[];

/** Input for local model discovery via `macrod discover-models`. */
export type MacrodDiscoverModelsInput = {
  baseUrl: string;
  apiKey?: string | null;
  protocol: ApiProtocol;
};

/** One model discovered by `macrod discover-models` (snake_case wire format). */
export type MacrodDiscoveredModel = {
  id: string;
  display_name?: string | null;
  owned_by?: string | null;
};

/** JSON output of `macrod discover-models`. */
export type MacrodDiscoveredModelsOutput = {
  endpoint: string;
  protocol: ApiProtocol;
  models: MacrodDiscoveredModel[];
};

const DESKTOP_ONLY_ERROR =
  'Local macrod commands are only available in the Macro desktop app';

function ensureDesktop(): void {
  if (!isDesktopPlatform()) {
    throw new Error(DESKTOP_ONLY_ERROR);
  }
}

/**
 * Returns true when an error comes from calling a desktop command on web or on
 * an older desktop binary that predates the command.
 */
export function isMacrodCommandUnavailable(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error ?? '');
  return (
    message.includes(DESKTOP_ONLY_ERROR) ||
    /command\s+\S+\s+not\s+found/i.test(message) ||
    /not allowed by acl/i.test(message) ||
    /macrod is not bundled/i.test(message)
  );
}

export function macrodStatus(): Promise<MacrodStatus> {
  return invoke<MacrodStatus>('macrod_status');
}

/** Subscribe to daemon snapshot changes; resolves to the unlisten function. */
export function onMacrodStatus(
  callback: (status: MacrodStatus) => void
): Promise<UnlistenFn> {
  return listen<MacrodStatus>('macrod-status', (event) =>
    callback(event.payload)
  );
}

export async function macrodSupport(): Promise<MacrodSupport> {
  if (!isDesktopPlatform()) {
    return { supported: false, defaultWorkspace: null };
  }
  try {
    return await invoke<MacrodSupport>('macrod_support');
  } catch (error) {
    if (isMacrodCommandUnavailable(error)) {
      return { supported: false, defaultWorkspace: null };
    }
    throw error;
  }
}

export async function macrodDetectAgents(): Promise<MacrodDetectedAgentsResponse> {
  ensureDesktop();
  return await invoke<MacrodDetectedAgentsResponse>('macrod_detect_agents');
}

export async function macrodAcpRegistryList(): Promise<MacrodRegistryListOutput> {
  ensureDesktop();
  return await invoke<MacrodRegistryListOutput>('macrod_acp_registry_list');
}

export async function macrodAcpRegistryInstall(
  agentId: string
): Promise<MacrodInstalledRegistryAgent> {
  ensureDesktop();
  return await invoke<MacrodInstalledRegistryAgent>(
    'macrod_acp_registry_install',
    { agentId }
  );
}

export async function macrodProvidersList(): Promise<MacrodProvidersListOutput> {
  ensureDesktop();
  return await invoke<MacrodProvidersListOutput>('macrod_providers_list');
}

export async function macrodProvidersSync(
  providers: MacrodProvidersSyncPayload
): Promise<MacrodProvidersListOutput> {
  ensureDesktop();
  return await invoke<MacrodProvidersListOutput>('macrod_providers_sync', {
    providers,
  });
}

export async function macrodDiscoverModels(
  input: MacrodDiscoverModelsInput
): Promise<MacrodDiscoveredModelsOutput> {
  ensureDesktop();
  return await invoke<MacrodDiscoveredModelsOutput>('macrod_discover_models', {
    baseUrl: input.baseUrl,
    apiKey: input.apiKey ?? null,
    protocol: input.protocol,
  });
}
