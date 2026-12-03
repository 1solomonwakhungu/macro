/**
 * Transport DTOs for the authentication service's `/providers` endpoints.
 *
 * Mirrors `services/authentication_service/src/api/providers/dto.rs`.
 */

/** High-level category of a configured AI provider instance. */
export type ProviderKind =
  | 'claude-code'
  | 'antigravity'
  | 'codex'
  | 'opencode'
  | 'hermes'
  | 'pi'
  | 'cursor'
  | 'acp-registry'
  | 'custom-provider';

/** Built-in first-class CLI harness kinds. */
export type BuiltInHarnessKind =
  | { kind: 'claude-code' }
  | { kind: 'antigravity' }
  | { kind: 'codex' }
  | { kind: 'opencode' }
  | { kind: 'hermes' }
  | { kind: 'pi' };

/** Which ACP harness launches for a configured provider. */
export type HarnessKind =
  | BuiltInHarnessKind
  | { kind: 'acp-registry'; agent_id: string }
  | { kind: 'custom-acp'; command: string; args?: string[] };

/** Wire API protocol spoken by a provider endpoint. */
export type ApiProtocol =
  | 'anthropic'
  | 'openai-compatible'
  | 'openai-responses'
  | 'google';

/** One model option configured on a provider instance. */
export interface ProviderModelOption {
  id: string;
  label?: string | null;
}

/** Safe public view of a stored provider instance (never contains plaintext secrets). */
export interface ProviderInstanceView {
  id: string;
  slug: string;
  displayName: string;
  providerKind: ProviderKind;
  harness: HarnessKind;
  apiProtocol: ApiProtocol;
  baseUrl?: string | null;
  hasApiKey: boolean;
  apiKeyHint?: string | null;
  envVars: Record<string, string>;
  secretEnvKeys: string[];
  acpRegistryId?: string | null;
  customCommand?: string | null;
  customArgs: string[];
  defaultModelId?: string | null;
  customModels: ProviderModelOption[];
  enabled: boolean;
  isDefaultForWorkspaceAi: boolean;
  createdAt: string;
  updatedAt: string;
}

/** Descriptor for one built-in CLI harness shipped alongside Macro. */
export interface BuiltInHarnessDescriptor {
  id: string;
  displayName: string;
  description: string;
  cliBinary: string;
  defaultProtocol: ApiProtocol;
  authHint: string;
  supportsCustomEndpoint: boolean;
}

/** Response returned by `GET /providers`. */
export interface ListProvidersResponse {
  builtInHarnesses: BuiltInHarnessDescriptor[];
  instances: ProviderInstanceView[];
}

/** Input payload to create a new provider instance. */
export interface CreateProviderInstance {
  slug?: string;
  displayName: string;
  providerKind: ProviderKind;
  harness?: HarnessKind;
  apiProtocol?: ApiProtocol;
  baseUrl?: string;
  apiKey?: string;
  envVars?: Record<string, string>;
  secretEnvVars?: Record<string, string>;
  acpRegistryId?: string;
  customCommand?: string;
  customArgs?: string[];
  defaultModelId?: string;
  customModels?: ProviderModelOption[];
  enabled?: boolean;
  isDefaultForWorkspaceAi?: boolean;
}

/** Partial update payload for `PATCH /providers/{id}`. */
export interface UpdateProviderInstance {
  slug?: string;
  displayName?: string;
  providerKind?: ProviderKind;
  harness?: HarnessKind;
  apiProtocol?: ApiProtocol;
  baseUrl?: string;
  clearBaseUrl?: boolean;
  apiKey?: string;
  clearApiKey?: boolean;
  envVars?: Record<string, string>;
  secretEnvVars?: Record<string, string>;
  removeSecretEnvKeys?: string[];
  acpRegistryId?: string;
  customCommand?: string;
  customArgs?: string[];
  defaultModelId?: string;
  customModels?: ProviderModelOption[];
  enabled?: boolean;
  isDefaultForWorkspaceAi?: boolean;
}

/** Request payload for `POST /providers/discover-models` (unsaved provider). */
export interface DiscoverModelsInput {
  baseUrl: string;
  apiProtocol: ApiProtocol;
  apiKey?: string;
}

/** One model discovered from a provider's `/models` endpoint. */
export interface DiscoveredModelOption {
  id: string;
  displayName?: string | null;
  ownedBy?: string | null;
}

/** Response payload for model discovery endpoints. */
export interface DiscoveredModelsResponse {
  endpoint: string;
  protocol: ApiProtocol;
  models: DiscoveredModelOption[];
}

/** One agent entry in the ACP Registry catalog. */
export interface AcpRegistryAgentSummary {
  id: string;
  name: string;
  version: string;
  description?: string | null;
  repository?: string | null;
  website?: string | null;
  icon?: string | null;
  license?: string | null;
  distributions: string[];
}

/** Response returned by `GET /providers/acp-registry`. */
export interface AcpRegistryCatalogResponse {
  version: string;
  agents: AcpRegistryAgentSummary[];
}
