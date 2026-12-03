import type {
  MacrodProviderSummary,
  MacrodProviderSyncEntry,
  MacrodRegistryAgentStatus,
  MacrodRegistryListOutput,
} from '@macro/tauri/macrod';
import type {
  AcpRegistryAgentSummary,
  AcpRegistryCatalogResponse,
  ApiProtocol,
  BuiltInHarnessDescriptor,
  BuiltInHarnessKind,
  CreateProviderInstance,
  DiscoveredModelOption,
  HarnessKind,
  ProviderInstanceView,
  ProviderKind,
  ProviderModelOption,
  UpdateProviderInstance,
} from '@service-auth/providers-types';

export type HarnessType = HarnessKind['kind'];

export type HarnessSelectOption = {
  value: HarnessType;
  label: string;
  description: string;
};

export const HARNESS_SELECT_OPTIONS: readonly HarnessSelectOption[] = [
  {
    value: 'claude-code',
    label: 'Claude Code',
    description:
      'Default harness for custom provider URLs and Anthropic-compatible proxies.',
  },
  {
    value: 'antigravity',
    label: 'Antigravity CLI (agy)',
    description: 'Google Antigravity agent CLI (`agy acp`).',
  },
  {
    value: 'codex',
    label: 'Codex',
    description: 'OpenAI Codex CLI over ACP.',
  },
  {
    value: 'opencode',
    label: 'OpenCode',
    description: 'Open-source OpenCode CLI supporting 75+ providers over ACP.',
  },
  {
    value: 'hermes',
    label: 'Hermes',
    description: 'Nous Research Hermes agent CLI over ACP.',
  },
  {
    value: 'pi',
    label: 'Pi',
    description: 'Lightweight Pi coding agent CLI over ACP.',
  },
  {
    value: 'acp-registry',
    label: 'ACP Registry Agent',
    description: 'Launch an agent from the official ACP Registry.',
  },
  {
    value: 'custom-acp',
    label: 'Custom ACP Command',
    description: 'Launch any ACP-compatible local command and arguments.',
  },
];

export type ApiProtocolSelectOption = {
  value: ApiProtocol;
  label: string;
  description: string;
};

export const API_PROTOCOL_OPTIONS: readonly ApiProtocolSelectOption[] = [
  {
    value: 'anthropic',
    label: 'Anthropic',
    description: 'Anthropic Messages API (/v1/messages)',
  },
  {
    value: 'openai-compatible',
    label: 'OpenAI Compatible',
    description: 'Chat Completions API (/v1/chat/completions)',
  },
  {
    value: 'openai-responses',
    label: 'OpenAI Responses',
    description: 'OpenAI Responses API (/v1/responses)',
  },
  {
    value: 'google',
    label: 'Google Gemini',
    description: 'Google Gemini GenerateContent API (/v1beta/models)',
  },
];

export type ProviderEnvRow = {
  id: string;
  key: string;
  value: string;
  isSecret: boolean;
};

export type ProviderFormDraft = {
  displayName: string;
  slug: string;
  providerKind: ProviderKind;
  harnessType: HarnessType;
  acpRegistryAgentId: string;
  customCommand: string;
  customArgsText: string;
  apiProtocol: ApiProtocol;
  protocolManuallySet: boolean;
  baseUrl: string;
  apiKey: string;
  clearApiKey: boolean;
  models: ProviderModelOption[];
  defaultModelId: string;
  envRows: ProviderEnvRow[];
  removedSecretEnvKeys: string[];
  enabled: boolean;
  isDefaultForWorkspaceAi: boolean;
};

export type ProviderFormPreset =
  | { kind: 'custom' }
  | { kind: 'builtin'; harness: BuiltInHarnessDescriptor }
  | {
      kind: 'acp-registry';
      agent: Pick<AcpRegistryAgentSummary, 'id' | 'name'>;
    };

export type ProviderFormErrors = Partial<
  Record<
    | 'displayName'
    | 'slug'
    | 'baseUrl'
    | 'acpRegistryAgentId'
    | 'customCommand'
    | 'envVars',
    string
  >
>;

export type ModelDiscoveryStrategy =
  | {
      kind: 'desktop-macrod';
      baseUrl: string;
      apiProtocol: ApiProtocol;
      apiKey?: string;
    }
  | {
      kind: 'backend-saved';
      providerId: string;
    }
  | {
      kind: 'backend-unsaved';
      baseUrl: string;
      apiProtocol: ApiProtocol;
      apiKey?: string;
    }
  | {
      kind: 'invalid';
      error: string;
    };

export type MergedAcpRegistryAgent = AcpRegistryAgentSummary & {
  installed: boolean;
  installedVersion: string | null;
  command: string | null;
  args: string[];
  fromDesktop: boolean;
};

const BUILT_IN_HARNESS_TYPES = new Set<BuiltInHarnessKind['kind']>([
  'claude-code',
  'antigravity',
  'codex',
  'opencode',
  'hermes',
  'pi',
]);

const BUILT_IN_PROVIDER_KINDS = new Set<ProviderKind>([
  'claude-code',
  'antigravity',
  'codex',
  'opencode',
  'hermes',
  'pi',
  'cursor',
]);

const SLUG_REGEX = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const MAX_DISPLAY_NAME_CHARS = 120;

export function isBuiltInHarnessType(
  value: string
): value is BuiltInHarnessKind['kind'] {
  return BUILT_IN_HARNESS_TYPES.has(value as BuiltInHarnessKind['kind']);
}

export function defaultProtocolForHarness(
  harnessType: HarnessType
): ApiProtocol {
  switch (harnessType) {
    case 'claude-code':
      return 'anthropic';
    case 'antigravity':
      return 'google';
    case 'codex':
      return 'openai-responses';
    case 'opencode':
    case 'hermes':
    case 'pi':
    case 'acp-registry':
    case 'custom-acp':
      return 'openai-compatible';
  }
}

export function harnessDisplayLabel(harness: HarnessKind): string {
  switch (harness.kind) {
    case 'claude-code':
      return 'Claude Code';
    case 'antigravity':
      return 'Antigravity CLI';
    case 'codex':
      return 'Codex';
    case 'opencode':
      return 'OpenCode';
    case 'hermes':
      return 'Hermes';
    case 'pi':
      return 'Pi';
    case 'acp-registry':
      return `ACP: ${harness.agent_id}`;
    case 'custom-acp':
      return harness.command ? `ACP: ${harness.command}` : 'Custom ACP';
  }
}

export function apiProtocolDisplayLabel(protocol: ApiProtocol): string {
  switch (protocol) {
    case 'anthropic':
      return 'Anthropic';
    case 'openai-compatible':
      return 'OpenAI Compatible';
    case 'openai-responses':
      return 'OpenAI Responses';
    case 'google':
      return 'Google Gemini';
  }
}

const OPENAI_COMPATIBLE_HOSTS = [
  'openrouter.ai',
  'groq.com',
  'together.xyz',
  'fireworks.ai',
  'deepseek.com',
  'mistral.ai',
  'api.x.ai',
  'ollama',
  'lmstudio',
] as const;

const OPENAI_COMPATIBLE_PORTS = new Set(['11434', '1234']);

/**
 * Auto-suggest an API wire protocol from the base URL when recognizable,
 * falling back to the selected harness's natural default.
 */
export function inferApiProtocol(
  baseUrl: string,
  harnessType: HarnessType
): ApiProtocol {
  const trimmed = baseUrl.trim();
  if (trimmed) {
    try {
      const parsed = new URL(trimmed);
      const host = parsed.hostname.toLowerCase();
      const path = parsed.pathname.toLowerCase();

      if (host.includes('anthropic') || path.includes('/v1/messages')) {
        return 'anthropic';
      }
      if (
        host.includes('googleapis.com') ||
        host.includes('gemini') ||
        path.includes('/v1beta')
      ) {
        return 'google';
      }
      if (path.includes('/responses')) {
        return 'openai-responses';
      }
      if (host === 'api.openai.com') {
        return harnessType === 'codex'
          ? 'openai-responses'
          : 'openai-compatible';
      }
      if (
        OPENAI_COMPATIBLE_HOSTS.some((needle) => host.includes(needle)) ||
        OPENAI_COMPATIBLE_PORTS.has(parsed.port)
      ) {
        return 'openai-compatible';
      }
    } catch {
      // Partial URL being typed: fall back to harness default.
    }
  }
  return defaultProtocolForHarness(harnessType);
}

/**
 * Validate an optional base URL matching `provider_configs::domain::helpers::validate_base_url`:
 * must be `http://` or `https://` with a non-empty host and no userinfo,
 * query string, or fragment.
 */
export function validateProviderBaseUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return 'Must be a valid http:// or https:// URL';
  }

  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return 'URL must start with http:// or https://';
  }
  if (!parsed.hostname) {
    return 'URL must include a host';
  }
  const afterScheme = trimmed.slice(trimmed.indexOf('://') + 3);
  const authorityEnd = afterScheme.search(/[/?#]/);
  const authority =
    authorityEnd === -1 ? afterScheme : afterScheme.slice(0, authorityEnd);
  if (parsed.username || parsed.password || authority.includes('@')) {
    return 'URL must not contain userinfo credentials';
  }
  if (
    parsed.search ||
    parsed.hash ||
    trimmed.includes('?') ||
    trimmed.includes('#')
  ) {
    return 'URL must not contain a query string or fragment';
  }
  return null;
}

export function validateProviderSlug(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (!SLUG_REGEX.test(trimmed)) {
    return 'Use 1–64 lowercase letters, digits, hyphens, or underscores';
  }
  return null;
}

export function validateEnvVarKey(key: string): string | null {
  const trimmed = key.trim();
  if (!trimmed) return 'Environment variable name cannot be empty';
  if (trimmed.includes('=') || trimmed.includes('\0') || /\s/.test(trimmed)) {
    return `Invalid environment variable name "${trimmed}"`;
  }
  return null;
}

/**
 * Parse space- or comma-separated CLI arguments, respecting single and double
 * quotes so arguments containing spaces stay intact.
 */
export function parseCustomArgs(raw: string): string[] {
  const trimmed = raw.trim();
  if (!trimmed) return [];
  const args: string[] = [];
  let current = '';
  let quote: '"' | "'" | null = null;

  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i]!;
    if (quote) {
      if (ch === quote) {
        quote = null;
      } else {
        current += ch;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (ch === ',' || /\s/.test(ch)) {
      if (current.length > 0) {
        args.push(current);
        current = '';
      }
      continue;
    }
    current += ch;
  }

  if (current.length > 0) {
    args.push(current);
  }
  return args;
}

export function formatCustomArgs(args: readonly string[]): string {
  return args
    .map((arg) => (/[\s,"']/.test(arg) ? JSON.stringify(arg) : arg))
    .join(' ');
}

function isPrivateIpv4(host: string): boolean {
  const parts = host.split('.');
  if (parts.length !== 4) return false;
  const octets = parts.map((part) => Number(part));
  if (
    octets.some(
      (value, index) =>
        !Number.isInteger(value) ||
        value < 0 ||
        value > 255 ||
        parts[index] === ''
    )
  ) {
    return false;
  }
  const [a, b] = octets as [number, number, number, number];
  return (
    a === 0 ||
    a === 10 ||
    a === 127 ||
    (a === 100 && b >= 64 && b <= 127) ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168)
  );
}

/**
 * Whether `raw` points at loopback or a private LAN host (e.g. local Ollama,
 * vLLM, LM Studio, or an internal proxy). On desktop these route to local
 * `macrod discover-models` instead of the cloud auth service.
 */
export function isPrivateOrLoopbackUrl(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return false;
  }

  const host = parsed.hostname
    .toLowerCase()
    .replace(/^\[|\]$/g, '')
    .replace(/\.$/, '');
  if (!host) return false;

  if (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host.endsWith('.local') ||
    host.endsWith('.internal') ||
    host.endsWith('.lan') ||
    host.endsWith('.home.arpa')
  ) {
    return true;
  }

  if (isPrivateIpv4(host)) return true;

  // IPv6 loopback, unspecified, ULA (fc00::/7), link-local (fe80::/10),
  // and IPv4-mapped loopback/private addresses (::ffff:...).
  if (host === '::1' || host === '0:0:0:0:0:0:0:1' || host === '::') {
    return true;
  }
  if (/^f[cd][0-9a-f]{2}:/.test(host) || /^fe[89ab][0-9a-f]:/.test(host)) {
    return true;
  }
  if (host.startsWith('::ffff:')) {
    const mapped = host.slice('::ffff:'.length);
    if (isPrivateIpv4(mapped)) return true;
    const hexMatch = /^([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(mapped);
    if (hexMatch) {
      const hi = Number.parseInt(hexMatch[1]!, 16);
      const lo = Number.parseInt(hexMatch[2]!, 16);
      const ipv4 = `${(hi >> 8) & 0xff}.${hi & 0xff}.${(lo >> 8) & 0xff}.${lo & 0xff}`;
      if (isPrivateIpv4(ipv4)) return true;
    }
  }
  return false;
}

/**
 * Decide whether model discovery runs locally via desktop `macrod`, against
 * the saved instance endpoint (reusing its encrypted server-side key), or
 * against the unsaved backend discovery endpoint.
 */
export function resolveModelDiscoveryStrategy(args: {
  draft: Pick<
    ProviderFormDraft,
    'baseUrl' | 'apiProtocol' | 'apiKey' | 'clearApiKey'
  >;
  original?: ProviderInstanceView;
  isDesktop: boolean;
}): ModelDiscoveryStrategy {
  const baseUrl = args.draft.baseUrl.trim();
  if (!baseUrl) {
    return {
      kind: 'invalid',
      error: 'Enter a base URL first to discover models.',
    };
  }
  const urlError = validateProviderBaseUrl(baseUrl);
  if (urlError) {
    return { kind: 'invalid', error: urlError };
  }

  const typedKey = args.draft.apiKey.trim();

  if (isPrivateOrLoopbackUrl(baseUrl) && args.isDesktop) {
    return {
      kind: 'desktop-macrod',
      baseUrl,
      apiProtocol: args.draft.apiProtocol,
      apiKey: typedKey || undefined,
    };
  }

  const unchangedSavedTarget =
    args.original !== undefined &&
    args.original.hasApiKey &&
    !args.draft.clearApiKey &&
    !typedKey &&
    (args.original.baseUrl ?? '').trim() === baseUrl &&
    args.original.apiProtocol === args.draft.apiProtocol;

  if (unchangedSavedTarget) {
    return {
      kind: 'backend-saved',
      providerId: args.original!.id,
    };
  }

  return {
    kind: 'backend-unsaved',
    baseUrl,
    apiProtocol: args.draft.apiProtocol,
    apiKey: typedKey || undefined,
  };
}

/** Normalize both backend camelCase and desktop macrod snake_case discovery entries. */
export function normalizeDiscoveredModels(
  models: readonly {
    id: string;
    displayName?: string | null;
    display_name?: string | null;
    ownedBy?: string | null;
    owned_by?: string | null;
  }[]
): DiscoveredModelOption[] {
  const seen = new Set<string>();
  const normalized: DiscoveredModelOption[] = [];
  for (const model of models) {
    const id = model.id.trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const displayName =
      (model.displayName ?? model.display_name)?.trim() || null;
    const ownedBy = (model.ownedBy ?? model.owned_by)?.trim() || null;
    normalized.push({ id, displayName, ownedBy });
  }
  return normalized;
}

export function createEmptyProviderFormDraft(
  preset: ProviderFormPreset = { kind: 'custom' }
): ProviderFormDraft {
  if (preset.kind === 'builtin') {
    const harnessType: HarnessType = isBuiltInHarnessType(preset.harness.id)
      ? preset.harness.id
      : 'claude-code';
    const providerKind: ProviderKind = BUILT_IN_PROVIDER_KINDS.has(
      preset.harness.id as ProviderKind
    )
      ? (preset.harness.id as ProviderKind)
      : 'custom-provider';
    return {
      displayName: '',
      slug: '',
      providerKind,
      harnessType,
      acpRegistryAgentId: '',
      customCommand: '',
      customArgsText: '',
      apiProtocol: preset.harness.defaultProtocol,
      protocolManuallySet: false,
      baseUrl: '',
      apiKey: '',
      clearApiKey: false,
      models: [],
      defaultModelId: '',
      envRows: [],
      removedSecretEnvKeys: [],
      enabled: true,
      isDefaultForWorkspaceAi: false,
    };
  }

  if (preset.kind === 'acp-registry') {
    return {
      displayName: preset.agent.name,
      slug: '',
      providerKind: 'acp-registry',
      harnessType: 'acp-registry',
      acpRegistryAgentId: preset.agent.id,
      customCommand: '',
      customArgsText: '',
      apiProtocol: 'openai-compatible',
      protocolManuallySet: false,
      baseUrl: '',
      apiKey: '',
      clearApiKey: false,
      models: [],
      defaultModelId: '',
      envRows: [],
      removedSecretEnvKeys: [],
      enabled: true,
      isDefaultForWorkspaceAi: false,
    };
  }

  // Custom provider URL + API key instances default to Claude Code harness.
  return {
    displayName: '',
    slug: '',
    providerKind: 'custom-provider',
    harnessType: 'claude-code',
    acpRegistryAgentId: '',
    customCommand: '',
    customArgsText: '',
    apiProtocol: 'anthropic',
    protocolManuallySet: false,
    baseUrl: '',
    apiKey: '',
    clearApiKey: false,
    models: [],
    defaultModelId: '',
    envRows: [],
    removedSecretEnvKeys: [],
    enabled: true,
    isDefaultForWorkspaceAi: false,
  };
}

export function draftFromProviderInstance(
  instance: ProviderInstanceView
): ProviderFormDraft {
  const harnessType = instance.harness.kind;
  const acpRegistryAgentId =
    instance.harness.kind === 'acp-registry'
      ? instance.harness.agent_id
      : (instance.acpRegistryId ?? '');
  const customCommand =
    instance.harness.kind === 'custom-acp'
      ? instance.harness.command
      : (instance.customCommand ?? '');
  const customArgs =
    instance.harness.kind === 'custom-acp'
      ? (instance.harness.args ?? [])
      : instance.customArgs;

  const envRows: ProviderEnvRow[] = Object.entries(instance.envVars).map(
    ([key, value], index) => ({
      id: `env-${index}-${key}`,
      key,
      value,
      isSecret: false,
    })
  );

  return {
    displayName: instance.displayName,
    slug: instance.slug,
    providerKind: instance.providerKind,
    harnessType,
    acpRegistryAgentId,
    customCommand,
    customArgsText: formatCustomArgs(customArgs),
    apiProtocol: instance.apiProtocol,
    protocolManuallySet: true,
    baseUrl: instance.baseUrl ?? '',
    apiKey: '',
    clearApiKey: false,
    models: instance.customModels.map((model) => ({
      id: model.id,
      label: model.label ?? undefined,
    })),
    defaultModelId: instance.defaultModelId ?? '',
    envRows,
    removedSecretEnvKeys: [],
    enabled: instance.enabled,
    isDefaultForWorkspaceAi: instance.isDefaultForWorkspaceAi,
  };
}

export function applyHarnessChange(
  draft: ProviderFormDraft,
  nextHarness: HarnessType
): ProviderFormDraft {
  const nextProtocol = draft.protocolManuallySet
    ? draft.apiProtocol
    : inferApiProtocol(draft.baseUrl, nextHarness);

  let nextProviderKind = draft.providerKind;
  if (nextHarness === 'acp-registry') {
    nextProviderKind = 'acp-registry';
  } else if (draft.providerKind === 'acp-registry') {
    nextProviderKind = draft.baseUrl.trim()
      ? 'custom-provider'
      : isBuiltInHarnessType(nextHarness)
        ? nextHarness
        : 'custom-provider';
  }

  return {
    ...draft,
    providerKind: nextProviderKind,
    harnessType: nextHarness,
    apiProtocol: nextProtocol,
  };
}

export function applyBaseUrlChange(
  draft: ProviderFormDraft,
  nextBaseUrl: string
): ProviderFormDraft {
  return {
    ...draft,
    baseUrl: nextBaseUrl,
    apiProtocol: draft.protocolManuallySet
      ? draft.apiProtocol
      : inferApiProtocol(nextBaseUrl, draft.harnessType),
  };
}

export function buildHarnessKind(draft: ProviderFormDraft): HarnessKind {
  switch (draft.harnessType) {
    case 'claude-code':
    case 'antigravity':
    case 'codex':
    case 'opencode':
    case 'hermes':
    case 'pi':
      return { kind: draft.harnessType };
    case 'acp-registry':
      return {
        kind: 'acp-registry',
        agent_id: draft.acpRegistryAgentId.trim(),
      };
    case 'custom-acp':
      return {
        kind: 'custom-acp',
        command: draft.customCommand.trim(),
        args: parseCustomArgs(draft.customArgsText),
      };
  }
}

export function validateProviderDraft(
  draft: ProviderFormDraft
): ProviderFormErrors {
  const errors: ProviderFormErrors = {};

  const displayName = draft.displayName.trim();
  if (!displayName) {
    errors.displayName = 'Name is required';
  } else if ([...displayName].length > MAX_DISPLAY_NAME_CHARS) {
    errors.displayName = `Name must be ${MAX_DISPLAY_NAME_CHARS} characters or fewer`;
  }

  const slugError = validateProviderSlug(draft.slug);
  if (slugError) errors.slug = slugError;

  const baseUrlError = validateProviderBaseUrl(draft.baseUrl);
  if (baseUrlError) errors.baseUrl = baseUrlError;

  if (
    draft.harnessType === 'acp-registry' &&
    !draft.acpRegistryAgentId.trim()
  ) {
    errors.acpRegistryAgentId = 'Select or enter an ACP Registry agent ID';
  }

  if (draft.harnessType === 'custom-acp' && !draft.customCommand.trim()) {
    errors.customCommand = 'Enter the ACP executable command';
  }

  for (const row of draft.envRows) {
    if (!row.key.trim() && !row.value.trim()) continue;
    const keyError = validateEnvVarKey(row.key);
    if (keyError) {
      errors.envVars = keyError;
      break;
    }
  }

  return errors;
}

function splitEnvRows(rows: readonly ProviderEnvRow[]): {
  envVars: Record<string, string>;
  secretEnvVars: Record<string, string>;
} {
  const envVars: Record<string, string> = {};
  const secretEnvVars: Record<string, string> = {};
  for (const row of rows) {
    const key = row.key.trim();
    if (!key) continue;
    if (row.isSecret) {
      if (row.value !== '') {
        secretEnvVars[key] = row.value;
      }
    } else {
      envVars[key] = row.value;
    }
  }
  return { envVars, secretEnvVars };
}

function normalizeModels(
  models: readonly ProviderModelOption[]
): ProviderModelOption[] {
  const seen = new Set<string>();
  const normalized: ProviderModelOption[] = [];
  for (const model of models) {
    const id = model.id.trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const label = model.label?.trim();
    normalized.push(label ? { id, label } : { id });
  }
  return normalized;
}

export function buildCreateProviderPayload(
  draft: ProviderFormDraft
): CreateProviderInstance {
  const harness = buildHarnessKind(draft);
  const { envVars, secretEnvVars } = splitEnvRows(draft.envRows);
  const customModels = normalizeModels(draft.models);
  const defaultModelId = draft.defaultModelId.trim();
  const baseUrl = draft.baseUrl.trim();
  const apiKey = draft.apiKey.trim();
  const slug = draft.slug.trim();
  const customArgs = harness.kind === 'custom-acp' ? (harness.args ?? []) : [];

  return {
    slug: slug || undefined,
    displayName: draft.displayName.trim(),
    providerKind: draft.providerKind,
    harness,
    apiProtocol: draft.apiProtocol,
    baseUrl: baseUrl || undefined,
    apiKey: apiKey || undefined,
    envVars,
    secretEnvVars,
    acpRegistryId:
      harness.kind === 'acp-registry' ? harness.agent_id : undefined,
    customCommand: harness.kind === 'custom-acp' ? harness.command : undefined,
    customArgs,
    defaultModelId: defaultModelId || undefined,
    customModels,
    enabled: draft.enabled,
    isDefaultForWorkspaceAi: draft.isDefaultForWorkspaceAi,
  };
}

export function buildUpdateProviderPayload(
  draft: ProviderFormDraft,
  original: ProviderInstanceView
): UpdateProviderInstance {
  const harness = buildHarnessKind(draft);
  const { envVars, secretEnvVars } = splitEnvRows(draft.envRows);
  const customModels = normalizeModels(draft.models);
  const baseUrl = draft.baseUrl.trim();
  const hadBaseUrl = Boolean(original.baseUrl?.trim());
  const apiKey = draft.apiKey.trim();
  const slug = draft.slug.trim();
  const defaultModelId = draft.defaultModelId.trim();
  const customArgs = harness.kind === 'custom-acp' ? (harness.args ?? []) : [];

  const payload: UpdateProviderInstance = {
    displayName: draft.displayName.trim(),
    providerKind: draft.providerKind,
    harness,
    apiProtocol: draft.apiProtocol,
    envVars,
    acpRegistryId: harness.kind === 'acp-registry' ? harness.agent_id : '',
    customCommand: harness.kind === 'custom-acp' ? harness.command : '',
    customArgs,
    defaultModelId: defaultModelId,
    customModels,
    enabled: draft.enabled,
    isDefaultForWorkspaceAi: draft.isDefaultForWorkspaceAi,
  };

  if (slug && slug !== original.slug) {
    payload.slug = slug;
  }

  if (baseUrl) {
    payload.baseUrl = baseUrl;
  } else if (hadBaseUrl) {
    payload.clearBaseUrl = true;
  }

  if (draft.clearApiKey) {
    payload.clearApiKey = true;
  } else if (apiKey) {
    payload.apiKey = apiKey;
  }

  if (Object.keys(secretEnvVars).length > 0) {
    payload.secretEnvVars = secretEnvVars;
  }

  if (draft.removedSecretEnvKeys.length > 0) {
    payload.removeSecretEnvKeys = [...new Set(draft.removedSecretEnvKeys)];
  }

  return payload;
}

/**
 * Upsert `next` into `instances`, replacing any existing item with the same
 * `id` or `slug` in place and dropping duplicate entries so local `macrod`
 * sync never submits duplicate provider IDs after a query invalidation refetch.
 */
export function upsertProviderInstance(
  instances: readonly ProviderInstanceView[],
  next: ProviderInstanceView
): ProviderInstanceView[] {
  const result: ProviderInstanceView[] = [];
  let replaced = false;
  for (const item of instances) {
    if (item.id === next.id || item.slug === next.slug) {
      if (!replaced) {
        result.push(next);
        replaced = true;
      }
      continue;
    }
    result.push(item);
  }
  if (!replaced) {
    result.push(next);
  }
  return result;
}

function dedupeProviderInstancesBySlug(
  instances: readonly ProviderInstanceView[]
): ProviderInstanceView[] {
  const deduped: ProviderInstanceView[] = [];
  const indexBySlug = new Map<string, number>();
  for (const instance of instances) {
    const slug = instance.slug.trim();
    if (!slug) continue;
    const existingIndex = indexBySlug.get(slug);
    if (existingIndex !== undefined) {
      deduped[existingIndex] = instance;
    } else {
      indexBySlug.set(slug, deduped.length);
      deduped.push(instance);
    }
  }
  return deduped;
}

function buildSyncedModels(instance: ProviderInstanceView): string[] {
  const seen = new Set<string>();
  const models: string[] = [];
  const defaultId = instance.defaultModelId?.trim();
  if (defaultId) {
    seen.add(defaultId);
    models.push(defaultId);
  }
  for (const model of instance.customModels) {
    const id = model.id.trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    models.push(id);
  }
  return models;
}

function buildSyncedEnvVars(
  instance: ProviderInstanceView,
  localEntry: MacrodProviderSummary | undefined,
  options: {
    isTarget: boolean;
    secretEnvVars?: Record<string, string>;
    removeSecretEnvKeys?: readonly string[];
  }
): Record<string, string> {
  const envVars: Record<string, string> = { ...instance.envVars };
  const removedKeys = new Set(
    options.isTarget ? (options.removeSecretEnvKeys ?? []) : []
  );

  // Preserve locally stored secret env values from `macrod.toml` for keys
  // still tracked in `instance.secretEnvKeys` so unrelated edits never wipe them.
  if (localEntry) {
    for (const secretKey of instance.secretEnvKeys) {
      if (
        !removedKeys.has(secretKey) &&
        !Object.hasOwn(envVars, secretKey) &&
        Object.hasOwn(localEntry.env_vars, secretKey)
      ) {
        const preserved = localEntry.env_vars[secretKey];
        if (preserved !== undefined) {
          envVars[secretKey] = preserved;
        }
      }
    }
  }

  if (options.isTarget && options.secretEnvVars) {
    for (const [key, value] of Object.entries(options.secretEnvVars)) {
      envVars[key] = value;
    }
  }

  return envVars;
}

/**
 * Build a `macrod providers set` sync payload from saved `ProviderInstanceView`
 * rows without ever wiping existing local API keys or saved secret env vars on
 * untouched instances.
 */
export function buildMacrodSyncPayload(
  instances: readonly ProviderInstanceView[],
  options: {
    updatedSlug?: string;
    previousSlug?: string;
    apiKey?: string;
    clearApiKey?: boolean;
    secretEnvVars?: Record<string, string>;
    removeSecretEnvKeys?: readonly string[];
    existingActiveProvider?: string | null;
    existingLocalProviders?: readonly MacrodProviderSummary[];
  } = {}
): {
  activeProvider: string | null;
  providers: MacrodProviderSyncEntry[];
} {
  const localBySlug = new Map<string, MacrodProviderSummary>();
  for (const local of options.existingLocalProviders ?? []) {
    localBySlug.set(local.id, local);
  }

  const deduped = dedupeProviderInstancesBySlug(instances);
  const entries: MacrodProviderSyncEntry[] = deduped.map((instance) => {
    const isTarget =
      options.updatedSlug !== undefined &&
      instance.slug === options.updatedSlug;
    const localEntry =
      localBySlug.get(instance.slug) ??
      (isTarget && options.previousSlug
        ? localBySlug.get(options.previousSlug)
        : undefined);
    const entry: MacrodProviderSyncEntry = {
      id: instance.slug,
      displayName: instance.displayName,
      harness: instance.harness,
      apiProtocol: instance.apiProtocol,
      baseUrl: instance.baseUrl ?? null,
      envVars: buildSyncedEnvVars(instance, localEntry, {
        isTarget,
        secretEnvVars: options.secretEnvVars,
        removeSecretEnvKeys: options.removeSecretEnvKeys,
      }),
      models: buildSyncedModels(instance),
      defaultModel: instance.defaultModelId ?? null,
      enabled: instance.enabled,
    };

    if (isTarget) {
      if (options.clearApiKey) {
        entry.clearApiKey = true;
      } else if (options.apiKey?.trim()) {
        entry.apiKey = options.apiKey.trim();
      }
    }

    return entry;
  });

  // Follow a slug rename if the active provider itself was renamed; otherwise
  // preserve the local daemon's active provider only while it still exists and
  // remains enabled so `macrod providers set` never fails validation.
  const requestedActive =
    options.previousSlug &&
    options.updatedSlug &&
    options.existingActiveProvider === options.previousSlug
      ? options.updatedSlug
      : (options.existingActiveProvider ?? null);
  const active =
    requestedActive &&
    entries.some(
      (entry) => entry.id === requestedActive && entry.enabled !== false
    )
      ? requestedActive
      : null;

  return {
    activeProvider: active,
    providers: entries,
  };
}

/**
 * Merge desktop `macrod registry list` install status onto the backend ACP
 * Registry catalog, preserving desktop-only entries when the backend catalog
 * is empty or offline.
 */
export function mergeAcpRegistryCatalog(
  backend: AcpRegistryCatalogResponse | undefined,
  desktop: MacrodRegistryListOutput | undefined
): MergedAcpRegistryAgent[] {
  const desktopById = new Map<string, MacrodRegistryAgentStatus>();
  for (const agent of desktop?.agents ?? []) {
    desktopById.set(agent.id, agent);
  }

  const merged: MergedAcpRegistryAgent[] = [];
  const seen = new Set<string>();

  for (const agent of desktop?.agents ?? []) {
    seen.add(agent.id);
    merged.push({
      id: agent.id,
      name: agent.name,
      version: agent.version,
      description: agent.description,
      repository: agent.repository,
      website: agent.website,
      icon: agent.icon,
      license: agent.license,
      distributions: agent.distributions,
      installed: agent.installed,
      installedVersion: agent.installed_version,
      command: agent.command,
      args: agent.args,
      fromDesktop: true,
    });
  }

  for (const agent of backend?.agents ?? []) {
    if (seen.has(agent.id)) continue;
    seen.add(agent.id);
    const local = desktopById.get(agent.id);
    merged.push({
      ...agent,
      installed: local?.installed ?? false,
      installedVersion: local?.installed_version ?? null,
      command: local?.command ?? null,
      args: local?.args ?? [],
      fromDesktop: Boolean(local),
    });
  }

  return merged;
}

export function filterAcpRegistryAgents(
  agents: readonly MergedAcpRegistryAgent[],
  query: string
): MergedAcpRegistryAgent[] {
  const normalized = query.trim().toLowerCase();
  if (!normalized) return [...agents];
  return agents.filter(
    (agent) =>
      agent.name.toLowerCase().includes(normalized) ||
      agent.id.toLowerCase().includes(normalized) ||
      (agent.description?.toLowerCase().includes(normalized) ?? false) ||
      agent.distributions.some((dist) =>
        dist.toLowerCase().includes(normalized)
      )
  );
}
