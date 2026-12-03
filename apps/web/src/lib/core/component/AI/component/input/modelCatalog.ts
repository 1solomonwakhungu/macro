import { modelLabel } from '@core/component/AI/constant/model-label';
import type { ProviderInstanceView } from '@service-auth/providers-types';
import { modelProvider } from '../ProviderIcon';

export type CatalogModelOption = {
  id: string;
  label: string;
  description?: string;
  /**
   * Explicit provider instance heading (e.g. "Claude Proxy", "OpenRouter",
   * "Local Ollama"). Takes precedence over inferred model authors so custom
   * providers render in their own dedicated section.
   */
  providerLabel?: string;
  /** Extra search terms (provider slug, harness name, protocol, raw model ID). */
  searchTerms?: readonly string[];
  /**
   * The heading the harness listed this model under (an ACP select group
   * name), also available as a search term.
   */
  group?: string;
};

export type ModelProviderGroup = {
  label: string;
  options: CatalogModelOption[];
};

export type ModelCatalog = {
  frontier: CatalogModelOption[];
  providers: ModelProviderGroup[];
};

/**
 * A version-looking token: alphanumerics and dots with a digit first or
 * second (`4.6`, `5`, `K3`, `o3`, `R1`), but not `GPT`, `Sol`, or `Mini`.
 */
function isVersionToken(token: string): boolean {
  const [first, second] = token;
  const startsLikeAVersion =
    (first !== undefined && /\d/.test(first)) ||
    (first !== undefined &&
      second !== undefined &&
      /[A-Za-z]/.test(first) &&
      /\d/.test(second));
  return startsLikeAVersion && /^[A-Za-z0-9.]+$/.test(token);
}

/**
 * The family a display name belongs to: the words before its first
 * version-looking token, with `GPT-5.6` split at the hyphen so the version is
 * seen. A name with no version, or one that starts with a version (`Auto`,
 * `o3 Pro`), is its own family.
 *
 * This is the same rule the Cursor ACP agent applies before it sends ACP
 * groups (`CursorModel::family` in `crates/cursor_cloud_agents`). It remains
 * searchable for harnesses that sent no groups.
 */
export function inferModelFamily(label: string): string {
  const tokens = label
    .split(/\s+/)
    .filter(Boolean)
    .flatMap((token) => {
      const hyphen = token.indexOf('-');
      const afterHyphen = token[hyphen + 1];
      return hyphen > 0 && afterHyphen !== undefined && /\d/.test(afterHyphen)
        ? [token.slice(0, hyphen), token.slice(hyphen + 1)]
        : [token];
    });
  const family: string[] = [];
  for (const token of tokens) {
    if (isVersionToken(token)) break;
    family.push(token);
  }
  if (family.length === 0 || family.length === tokens.length)
    return label.trim();
  return family.join(' ');
}

const PROVIDER_PATTERNS: [RegExp, string][] = [
  [/^(anthropic|claude|opus|sonnet|haiku)\b/, 'Anthropic'],
  [/^(openai|gpt|chatgpt|codex|sol|astra)\b|^o[134](?:$|[ -])/, 'OpenAI'],
  [/^(google|gemini|gemma)\b/, 'Google'],
  [/^(cursor[ -])?grok\b|^xai\b/, 'xAI'],
  [/^deepseek\b/, 'DeepSeek'],
  [/^(kimi|moonshot)\b/, 'Moonshot AI'],
  [/^glm(?=\b|\d)|^(z\.ai|zai)\b/, 'Z.ai'],
  [/^qwen(?=\b|\d)|^alibaba\b/, 'Alibaba'],
  [/^minimax\b/, 'MiniMax'],
  [/^llama(?=\b|\d)|^meta\b/, 'Meta'],
  [/^(nemotron|nvidia)\b/, 'NVIDIA'],
  [/^(mistral|mixtral|codestral|devstral)\b/, 'Mistral'],
  [/^muse\b/, 'Muse'],
  [/^cursor\b/, 'Cursor'],
];

const BUILT_IN_MODEL_GATEWAYS = new Set([
  'anthropic',
  'openai',
  'google',
  'fireworks',
  'cerebras',
  'cursor',
]);

const GENERIC_GROUP_LABELS = new Set([
  'macro',
  'auto',
  'automatic',
  'default',
  'legacy',
  'other models',
  'cursor',
  'claude',
  'gpt',
  'gemini',
  'glm',
  'qwen',
  'kimi',
  'deepseek',
  'llama',
  'mistral',
  'minimax',
  'grok',
  'muse',
  'nvidia',
  'nemotron',
]);

/**
 * Explicit provider heading for a user-configured custom provider model:
 * either `option.providerLabel`, or a non-generic ACP `group` attached to a
 * `<slug>/<model-id>` option advertised by `agent_harness_service`.
 */
export function customProviderGroupLabel(
  option: CatalogModelOption
): string | undefined {
  const explicit = option.providerLabel?.trim();
  if (explicit) return explicit;

  const group = option.group?.trim();
  if (!group || GENERIC_GROUP_LABELS.has(group.toLowerCase())) {
    return undefined;
  }
  const slash = option.id.indexOf('/');
  if (slash <= 0 || slash === option.id.length - 1) return undefined;
  const prefix = option.id.slice(0, slash).toLowerCase();
  if (BUILT_IN_MODEL_GATEWAYS.has(prefix)) return undefined;
  return group;
}

/** Whether `option` belongs to a user-configured custom provider instance. */
export function isCustomProviderOption(option: CatalogModelOption): boolean {
  return customProviderGroupLabel(option) !== undefined;
}

function harnessSearchTerms(harness: ProviderInstanceView['harness']): {
  label: string;
  terms: string[];
} {
  switch (harness.kind) {
    case 'claude-code':
      return { label: 'Claude Code', terms: ['claude-code', 'claude code'] };
    case 'antigravity':
      return {
        label: 'Antigravity CLI',
        terms: ['antigravity', 'antigravity cli', 'agy'],
      };
    case 'codex':
      return { label: 'Codex', terms: ['codex'] };
    case 'opencode':
      return { label: 'OpenCode', terms: ['opencode', 'open-code'] };
    case 'hermes':
      return { label: 'Hermes', terms: ['hermes'] };
    case 'pi':
      return { label: 'Pi', terms: ['pi'] };
    case 'acp-registry':
      return {
        label: `ACP: ${harness.agent_id}`,
        terms: ['acp', 'acp-registry', harness.agent_id],
      };
    case 'custom-acp':
      return {
        label: `ACP: ${harness.command}`,
        terms: ['acp', 'custom-acp', harness.command],
      };
  }
}

/**
 * Convert enabled user provider instances into grouped `CatalogModelOption`
 * entries (`<slug>/<model-id>`), deduplicating by qualified ID.
 */
export function providerInstancesToCatalogOptions(
  instances: readonly ProviderInstanceView[]
): CatalogModelOption[] {
  const seen = new Set<string>();
  const options: CatalogModelOption[] = [];

  for (const instance of instances) {
    if (!instance.enabled) continue;
    const slug = instance.slug.trim();
    if (!slug) continue;

    const configured = [...instance.customModels];
    const defaultId = instance.defaultModelId?.trim();
    if (
      defaultId &&
      !configured.some((model) => model.id.trim() === defaultId)
    ) {
      configured.unshift({ id: defaultId });
    }

    const harness = harnessSearchTerms(instance.harness);
    for (const model of configured) {
      const rawId = model.id.trim();
      if (!rawId) continue;
      const qualifiedId = rawId.startsWith(`${slug}/`)
        ? rawId
        : `${slug}/${rawId}`;
      if (seen.has(qualifiedId)) continue;
      seen.add(qualifiedId);

      const label = model.label?.trim() || modelLabel(rawId);
      options.push({
        id: qualifiedId,
        label,
        providerLabel: instance.displayName,
        group: instance.displayName,
        description: `${instance.displayName} · ${harness.label}`,
        searchTerms: [
          slug,
          instance.displayName,
          harness.label,
          ...harness.terms,
          instance.apiProtocol,
          rawId,
        ],
      });
    }
  }

  return options;
}

/** Merge two model lists, keeping the first occurrence of each model ID. */
export function mergeCatalogModelOptions(
  primary: readonly CatalogModelOption[],
  extra: readonly CatalogModelOption[]
): CatalogModelOption[] {
  if (extra.length === 0) return [...primary];
  const seen = new Set(primary.map((option) => option.id));
  const merged = [...primary];
  for (const option of extra) {
    if (seen.has(option.id)) continue;
    seen.add(option.id);
    merged.push(option);
  }
  return merged;
}

/**
 * Enrich `<slug>/<model-id>` options advertised by `agent_harness_service` with
 * matching provider metadata (explicit `providerLabel` + harness search terms)
 * so searching by provider name, harness, or model ID always matches.
 */
export function enrichCatalogOptionsWithProviders(
  options: readonly CatalogModelOption[],
  instances: readonly ProviderInstanceView[]
): CatalogModelOption[] {
  if (instances.length === 0) return [...options];
  const bySlug = new Map<string, ProviderInstanceView>();
  for (const instance of instances) {
    if (instance.enabled) bySlug.set(instance.slug.toLowerCase(), instance);
  }
  if (bySlug.size === 0) return [...options];

  return options.map((option) => {
    const slash = option.id.indexOf('/');
    if (slash <= 0) return option;
    const slug = option.id.slice(0, slash).toLowerCase();
    const instance = bySlug.get(slug);
    if (!instance) return option;
    const harness = harnessSearchTerms(instance.harness);
    const rawId = option.id.slice(slash + 1);
    return {
      ...option,
      providerLabel: option.providerLabel ?? instance.displayName,
      group: option.group ?? instance.displayName,
      description:
        option.description ?? `${instance.displayName} · ${harness.label}`,
      searchTerms: [
        ...(option.searchTerms ?? []),
        instance.slug,
        instance.displayName,
        harness.label,
        ...harness.terms,
        instance.apiProtocol,
        rawId,
      ],
    };
  });
}

/** Model authors or explicit user provider instance headings. */
export function modelProviderLabel(option: CatalogModelOption): string {
  const customGroup = customProviderGroupLabel(option);
  if (customGroup) return customGroup;

  const id = option.id.toLowerCase().replace(/^[\w.-]+\//, '');
  const name = option.label.toLowerCase();
  const group = option.group?.toLowerCase() ?? '';
  const matches = (pattern: RegExp) =>
    pattern.test(id) || pattern.test(name) || pattern.test(group);
  if (matches(/^(auto|automatic|default)(?:$|[ -])/)) return 'Automatic';
  const known =
    modelProvider(option.id) ??
    modelProvider(id) ??
    modelProvider(name.replace(/\s+/g, '-'));
  if (known) {
    return {
      anthropic: 'Anthropic',
      openai: 'OpenAI',
      google: 'Google',
      kimi: 'Moonshot AI',
      deepseek: 'DeepSeek',
      muse: 'Muse',
    }[known];
  }
  return (
    PROVIDER_PATTERNS.find(([pattern]) => matches(pattern))?.[1] ??
    'Other models'
  );
}

/**
 * Auto, then flagship choices, followed by Gemini. Prefer the base model over effort/speed
 * variants; every other variant remains in its provider's section. Include
 * suggested choices in provider groups when building the complete catalog.
 */
export function buildModelCatalog(
  options: readonly CatalogModelOption[],
  includeSuggested = false
): ModelCatalog {
  const frontierPatterns = [
    /^auto$/i,
    /^(?:claude[ -])?opus[ -]5[.-]5(?:$|[ -])/i,
    /^(?:claude[ -])?sonnet[ -]5[.-]5(?:$|[ -])/i,
    /^(?:gpt[ -]\d+(?:\.\d+)?[ -])?sol(?:$|[ -])|^gpt[ -]5\.6(?:[ -]sol)?(?:$|[ -](?:high|medium|low|fast)\b)/i,
    /^(?:gpt[ -]\d+(?:\.\d+)?[ -])?astra(?:$|[ -])/i,
    /^gemini\b/i,
  ];
  const builtInOptions = options.filter(
    (option) => !isCustomProviderOption(option)
  );
  const frontier: CatalogModelOption[] = [];
  for (const pattern of frontierPatterns) {
    const candidates = builtInOptions.filter((option) =>
      pattern.test(option.label)
    );
    const base = candidates.find(
      (option) => !/\b(high|medium|low|fast|thinking|max)\b/i.test(option.label)
    );
    const choice = base ?? candidates[0];
    if (choice && !frontier.some((option) => option.id === choice.id))
      frontier.push(choice);
  }
  const frontierIds = new Set(frontier.map((option) => option.id));
  const providers: ModelProviderGroup[] = [];
  for (const option of options) {
    if (!includeSuggested && frontierIds.has(option.id)) continue;
    const label = modelProviderLabel(option);
    const provider = providers.find((candidate) => candidate.label === label);
    if (provider) provider.options.push(option);
    else providers.push({ label, options: [option] });
  }
  // Major providers first, then the rest alphabetically; automatic routing
  // stays discoverable immediately below the frontier section.
  const leading = ['Automatic', 'Anthropic', 'OpenAI', 'Google'];
  providers.sort((a, b) => {
    const rank = (label: string) => {
      const index = leading.indexOf(label);
      return index >= 0
        ? index
        : label === 'Other models'
          ? leading.length + 1
          : leading.length;
    };
    return rank(a.label) - rank(b.label) || a.label.localeCompare(b.label);
  });
  return { frontier, providers };
}

/**
 * Whether a search query hits this model by name, heading, id, provider label,
 * description, or extra search terms (such as harness name or provider slug).
 */
export function matchesModelQuery(option: CatalogModelOption, query: string) {
  const family = option.group ?? inferModelFamily(option.label);
  return (
    option.label.toLowerCase().includes(query) ||
    family.toLowerCase().includes(query) ||
    option.id.toLowerCase().includes(query) ||
    modelProviderLabel(option).toLowerCase().includes(query) ||
    (option.description?.toLowerCase().includes(query) ?? false) ||
    (option.searchTerms?.some((term) => term.toLowerCase().includes(query)) ??
      false)
  );
}
