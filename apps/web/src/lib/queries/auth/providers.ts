import { throwOnErr } from '@core/util/result';
import { queryClient } from '@queries/client';
import { authServiceClient } from '@service-auth/client';
import type {
  AcpRegistryCatalogResponse,
  BuiltInHarnessDescriptor,
  CreateProviderInstance,
  DiscoverModelsInput,
  ListProvidersResponse,
  UpdateProviderInstance,
} from '@service-auth/providers-types';
import {
  QueryClientContext,
  useMutation,
  useQuery,
} from '@tanstack/solid-query';
import { useContext } from 'solid-js';

import { authKeys } from './keys';

/**
 * Fallback catalog mirroring `crates/provider_configs::domain::helpers::built_in_harnesses`
 * so the Settings -> Providers page paints built-in harnesses immediately while
 * `/providers` loads or when offline.
 */
export const BUILT_IN_HARNESSES_FALLBACK: BuiltInHarnessDescriptor[] = [
  {
    id: 'claude-code',
    displayName: 'Claude Code',
    description:
      "Anthropic's Claude Code CLI over ACP; default harness for custom endpoints.",
    cliBinary: 'claude',
    defaultProtocol: 'anthropic',
    authHint:
      'Sign in with `claude login` or supply ANTHROPIC_AUTH_TOKEN / custom URL.',
    supportsCustomEndpoint: true,
  },
  {
    id: 'antigravity',
    displayName: 'Antigravity CLI',
    description:
      'Google Antigravity agent CLI (`agy acp`) with multi-provider support.',
    cliBinary: 'agy',
    defaultProtocol: 'google',
    authHint:
      'Sign in with `agy` or supply an API key and optional custom base URL.',
    supportsCustomEndpoint: true,
  },
  {
    id: 'codex',
    displayName: 'Codex',
    description:
      'OpenAI Codex CLI over ACP with OpenAI Responses and compatible endpoints.',
    cliBinary: 'codex',
    defaultProtocol: 'openai-responses',
    authHint:
      'Sign in with `codex login` or supply OPENAI_API_KEY / custom base URL.',
    supportsCustomEndpoint: true,
  },
  {
    id: 'opencode',
    displayName: 'OpenCode',
    description:
      'Open-source OpenCode CLI supporting 75+ model providers over ACP.',
    cliBinary: 'opencode',
    defaultProtocol: 'openai-compatible',
    authHint:
      'Configure provider credentials in OpenCode or pass custom URL + API key.',
    supportsCustomEndpoint: true,
  },
  {
    id: 'hermes',
    displayName: 'Hermes',
    description: 'Nous Research Hermes agent CLI over ACP.',
    cliBinary: 'hermes',
    defaultProtocol: 'openai-compatible',
    authHint: 'Configure Hermes credentials or pass custom URL + API key.',
    supportsCustomEndpoint: true,
  },
  {
    id: 'pi',
    displayName: 'Pi',
    description: 'Lightweight Pi coding agent CLI over ACP.',
    cliBinary: 'pi',
    defaultProtocol: 'openai-compatible',
    authHint: 'Configure Pi provider credentials or pass custom URL + API key.',
    supportsCustomEndpoint: true,
  },
  {
    id: 'cursor',
    displayName: 'Cursor',
    description:
      'Cursor Agent CLI and cloud sessions authenticated with a Cursor API key.',
    cliBinary: 'cursor',
    defaultProtocol: 'openai-compatible',
    authHint: 'Authenticate with a Cursor API key (`crsr_...` / `grok_...`).',
    supportsCustomEndpoint: false,
  },
];

const EMPTY_PROVIDERS: ListProvidersResponse = {
  builtInHarnesses: BUILT_IN_HARNESSES_FALLBACK,
  instances: [],
};

const EMPTY_ACP_REGISTRY: AcpRegistryCatalogResponse = {
  version: '',
  agents: [],
};

function fetchProviders() {
  return throwOnErr(() => authServiceClient.listProviders());
}

function fetchAcpRegistry() {
  return throwOnErr(() => authServiceClient.listAcpRegistry());
}

async function invalidateProviderCatalogs() {
  await Promise.all([
    queryClient.invalidateQueries({
      queryKey: authKeys.providers.queryKey,
    }),
    // Refresh in-memory and runtime model catalogs so configured providers
    // show up in workspace AI and agent pickers right away.
    queryClient.invalidateQueries({
      queryKey: ['agent-models', 'load'],
    }),
  ]);
}

/**
 * Built-in CLI harnesses and the signed-in user's configured provider
 * instances. Uses non-suspending `placeholderData` so composers and settings
 * paint immediately on first render.
 */
export function useProvidersQuery(enabled: () => boolean = () => true) {
  return useQuery(() => ({
    queryKey: authKeys.providers.queryKey,
    enabled: enabled(),
    queryFn: fetchProviders,
    placeholderData: EMPTY_PROVIDERS,
  }));
}

/**
 * Safe variant for shared composers (`ModelSelector`, `ChatInput`) that may
 * mount in isolated debug or test harnesses without a `<QueryClientProvider>`.
 * When a `QueryClientProvider` is mounted (all production views), behaves
 * identically to {@link useProvidersQuery}.
 */
export function useOptionalProvidersQuery(enabled: () => boolean = () => true) {
  const contextClient = useContext(QueryClientContext);
  return useQuery(
    () => ({
      queryKey: authKeys.providers.queryKey,
      enabled: Boolean(contextClient) && enabled(),
      queryFn: fetchProviders,
      placeholderData: EMPTY_PROVIDERS,
    }),
    () => contextClient?.() ?? queryClient
  );
}

/** Create a new provider instance owned by the signed-in user. */
export function useCreateProviderMutation() {
  return useMutation(() => ({
    mutationFn: async (input: CreateProviderInstance) =>
      throwOnErr(async () => await authServiceClient.createProvider(input)),
    onSuccess: invalidateProviderCatalogs,
  }));
}

/** Update an existing provider instance owned by the signed-in user. */
export function useUpdateProviderMutation() {
  return useMutation(() => ({
    mutationFn: async (args: { id: string; input: UpdateProviderInstance }) =>
      throwOnErr(
        async () => await authServiceClient.updateProvider(args.id, args.input)
      ),
    onSuccess: invalidateProviderCatalogs,
  }));
}

/** Delete an owned provider instance. */
export function useDeleteProviderMutation() {
  return useMutation(() => ({
    mutationFn: async (id: string) =>
      throwOnErr(async () => await authServiceClient.deleteProvider(id)),
    onSuccess: invalidateProviderCatalogs,
  }));
}

/** Probe an unsaved provider endpoint URL and optional API key for models. */
export function useDiscoverUnsavedProviderModels() {
  return useMutation(() => ({
    mutationFn: async (input: DiscoverModelsInput) =>
      throwOnErr(
        async () => await authServiceClient.discoverUnsavedProviderModels(input)
      ),
  }));
}

/** Probe a saved provider instance using its stored encrypted credentials. */
export function useDiscoverSavedProviderModels() {
  return useMutation(() => ({
    mutationFn: async (id: string) =>
      throwOnErr(
        async () => await authServiceClient.discoverProviderModels(id)
      ),
  }));
}

/** Cached official ACP Registry catalog returned by the auth service. */
export function useAcpRegistryQuery(enabled: () => boolean = () => true) {
  return useQuery(() => ({
    queryKey: authKeys.acpRegistry.queryKey,
    enabled: enabled(),
    queryFn: fetchAcpRegistry,
    placeholderData: EMPTY_ACP_REGISTRY,
    staleTime: 10 * 60 * 1000,
  }));
}
