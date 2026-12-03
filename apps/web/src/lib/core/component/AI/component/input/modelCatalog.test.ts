import { modelSelection } from '@app/features/agents-view/core/model-selection';
import type { ProviderInstanceView } from '@service-auth/providers-types';
import { describe, expect, it } from 'vitest';
import {
  buildModelCatalog,
  type CatalogModelOption,
  enrichCatalogOptionsWithProviders,
  isCustomProviderOption,
  matchesModelQuery,
  mergeCatalogModelOptions,
  providerInstancesToCatalogOptions,
} from './modelCatalog';

describe('model catalog sections', () => {
  it('keeps flagship models first and leaves all other variants in their providers', () => {
    const options: CatalogModelOption[] = [
      { id: 'sol-high', label: 'GPT-5.6 Sol High' },
      { id: 'opus-fast', label: 'Opus 5.5 Fast' },
      { id: 'google/gemini-4-hydrogen', label: 'Gemini 4 Hydrogen' },
      { id: 'openai/gpt-6-astra', label: 'GPT-6 Astra' },
      { id: 'sonnet', label: 'Sonnet 5.5' },
      { id: 'sol', label: 'GPT-5.6 Sol' },
      { id: 'opus', label: 'Opus 5.5' },
      { id: 'opus-old', label: 'Opus 4.8' },
    ];
    const catalog = buildModelCatalog(options);
    expect(catalog.frontier.map((option) => option.id)).toEqual([
      'opus',
      'sonnet',
      'sol',
      'openai/gpt-6-astra',
      'google/gemini-4-hydrogen',
    ]);
    expect(
      catalog.providers
        .find((group) => group.label === 'Anthropic')
        ?.options.map((option) => option.id)
    ).toEqual(['opus-fast', 'opus-old']);
    expect(
      catalog.providers
        .find((group) => group.label === 'OpenAI')
        ?.options.map((option) => option.id)
    ).toEqual(['sol-high']);
    const displayed = [
      ...catalog.frontier,
      ...catalog.providers.flatMap((group) => group.options),
    ];
    expect(displayed.map((option) => option.id).sort()).toEqual(
      options.map((option) => option.id).sort()
    );
  });

  it('leads the suggested choices with Auto', () => {
    const catalog = buildModelCatalog([
      { id: 'anthropic/claude-opus-5-5', label: 'Opus 5.5' },
      { id: 'auto', label: 'Auto' },
      { id: 'fireworks/kimi-k3', label: 'Kimi K3' },
    ]);
    expect(catalog.frontier.map((option) => option.id)).toEqual([
      'auto',
      'anthropic/claude-opus-5-5',
    ]);
  });

  it('does not invent frontier choices for a restricted catalog', () => {
    const option = { id: 'custom', label: 'Custom model' };
    expect(buildModelCatalog([option])).toEqual({
      frontier: [],
      providers: [{ label: 'Other models', options: [option] }],
    });
  });

  it('groups routed and bare models by author rather than their serving gateway', () => {
    const catalog = buildModelCatalog([
      { id: 'fireworks/glm-5p3', label: 'GLM 5.3', group: 'GLM' },
      { id: 'fireworks/qwen3p8-max', label: 'Qwen3.8 Max' },
      { id: 'cerebras/gpt-oss-120b', label: 'GPT OSS 120B' },
      { id: 'fireworks/kimi-k3', label: 'Kimi K3' },
      { id: 'grok-4.6', label: 'Cursor Grok 4.6' },
      { id: 'auto', label: 'Auto' },
      { id: 'private-model', label: 'Custom model' },
    ]);
    expect(catalog.frontier.map((option) => option.id)).toEqual(['auto']);
    expect(catalog.providers.map((group) => group.label)).toEqual([
      'OpenAI',
      'Alibaba',
      'Moonshot AI',
      'xAI',
      'Z.ai',
      'Other models',
    ]);
  });

  it('keeps distinct model IDs with the same display name selectable', () => {
    const options = [
      { id: 'model-a', label: 'Custom model' },
      { id: 'model-b', label: 'Custom model' },
    ];
    expect(buildModelCatalog(options).providers[0]?.options).toEqual(options);
  });

  it('finds a model by provider even when the runtime used a bare ID', () => {
    expect(matchesModelQuery({ id: 'glm-5p3', label: 'GLM 5.3' }, 'z.ai')).toBe(
      true
    );
    expect(
      matchesModelQuery({ id: 'gpt-5.6', label: 'GPT-5.6' }, 'openai')
    ).toBe(true);
    expect(
      matchesModelQuery(
        { id: 'gemini', label: 'Gemini 3.8 Flash' },
        'anthropic'
      )
    ).toBe(false);
  });
});

const CLAUDE_PROXY: ProviderInstanceView = {
  id: '11111111-1111-4111-8111-111111111111',
  slug: 'claude-proxy',
  displayName: 'Claude Proxy',
  providerKind: 'custom-provider',
  harness: { kind: 'claude-code' },
  apiProtocol: 'anthropic',
  baseUrl: 'https://proxy.example.com/v1',
  hasApiKey: true,
  apiKeyHint: '••••4321',
  envVars: {},
  secretEnvKeys: [],
  acpRegistryId: null,
  customCommand: null,
  customArgs: [],
  defaultModelId: 'claude-sonnet-4-5',
  customModels: [
    { id: 'claude-sonnet-4-5', label: 'Sonnet 4.5 (Proxy)' },
    { id: 'claude-proxy/claude-opus-4-6', label: 'Opus 4.6 (Proxy)' },
  ],
  enabled: true,
  isDefaultForWorkspaceAi: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
};

const LOCAL_OLLAMA: ProviderInstanceView = {
  id: '22222222-2222-4222-8222-222222222222',
  slug: 'local-ollama',
  displayName: 'Local Ollama',
  providerKind: 'custom-provider',
  harness: { kind: 'antigravity' },
  apiProtocol: 'openai-compatible',
  baseUrl: 'http://localhost:11434/v1',
  hasApiKey: false,
  apiKeyHint: null,
  envVars: {},
  secretEnvKeys: [],
  acpRegistryId: null,
  customCommand: null,
  customArgs: [],
  defaultModelId: 'llama3.3',
  customModels: [],
  enabled: true,
  isDefaultForWorkspaceAi: false,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
};

const DISABLED_PROVIDER: ProviderInstanceView = {
  ...LOCAL_OLLAMA,
  id: '33333333-3333-4333-8333-333333333333',
  slug: 'disabled-proxy',
  displayName: 'Disabled Proxy',
  enabled: false,
};

describe('custom user providers in model catalog', () => {
  it('converts enabled provider instances into deduplicated <slug>/<model-id> options', () => {
    const options = providerInstancesToCatalogOptions([
      CLAUDE_PROXY,
      LOCAL_OLLAMA,
      DISABLED_PROVIDER,
    ]);

    expect(options.map((option) => option.id)).toEqual([
      'claude-proxy/claude-sonnet-4-5',
      'claude-proxy/claude-opus-4-6',
      'local-ollama/llama3.3',
    ]);
    expect(options[0]).toMatchObject({
      label: 'Sonnet 4.5 (Proxy)',
      providerLabel: 'Claude Proxy',
    });
    expect(options[2]).toMatchObject({
      providerLabel: 'Local Ollama',
    });
    expect(options.every(isCustomProviderOption)).toBe(true);
  });

  it('groups custom provider models under their own provider heading without hijacking built-in frontier slots', () => {
    const builtIn: CatalogModelOption[] = [
      { id: 'anthropic/claude-sonnet-5-5', label: 'Sonnet 5.5' },
      { id: 'google/gemini-4-hydrogen', label: 'Gemini 4 Hydrogen' },
    ];
    const custom = providerInstancesToCatalogOptions([
      CLAUDE_PROXY,
      LOCAL_OLLAMA,
    ]);
    const merged = mergeCatalogModelOptions(builtIn, [
      ...custom,
      {
        id: 'claude-proxy/gemini-2.5-pro',
        label: 'Gemini 2.5 Pro',
        providerLabel: 'Claude Proxy',
      },
    ]);

    const catalog = buildModelCatalog(merged, true);
    expect(catalog.frontier.map((option) => option.id)).toEqual([
      'anthropic/claude-sonnet-5-5',
      'google/gemini-4-hydrogen',
    ]);
    expect(catalog.providers.map((group) => group.label)).toEqual([
      'Anthropic',
      'Google',
      'Claude Proxy',
      'Local Ollama',
    ]);
    expect(
      catalog.providers
        .find((group) => group.label === 'Claude Proxy')
        ?.options.map((option) => option.id)
    ).toEqual([
      'claude-proxy/claude-sonnet-4-5',
      'claude-proxy/claude-opus-4-6',
      'claude-proxy/gemini-2.5-pro',
    ]);
  });

  it('groups agent_harness_service <slug>/<model-id> models by provider name and matches provider, harness, and model ID searches', () => {
    const rawFromHarness: CatalogModelOption[] = [
      { id: 'auto', label: 'Auto', group: 'Macro' },
      {
        id: 'anthropic/claude-sonnet-5-5',
        label: 'Sonnet 5.5',
        group: 'Macro',
      },
      {
        id: 'claude-proxy/claude-sonnet-4-5',
        label: 'Sonnet 4.5',
        group: 'Claude Proxy',
      },
      {
        id: 'local-ollama/llama3.3',
        label: 'Llama 3.3',
        group: 'Local Ollama',
      },
    ];

    const enriched = enrichCatalogOptionsWithProviders(rawFromHarness, [
      CLAUDE_PROXY,
      LOCAL_OLLAMA,
    ]);

    const selection = modelSelection(enriched, [], '', true);
    expect(selection.allProviders.map((group) => group.label)).toEqual([
      'Anthropic',
      'Claude Proxy',
      'Local Ollama',
    ]);

    // Search by provider display name
    expect(
      modelSelection(enriched, [], 'claude proxy', true).allModels.map(
        (m) => m.id
      )
    ).toEqual(['claude-proxy/claude-sonnet-4-5']);

    // Search by harness name (antigravity / agy)
    expect(
      modelSelection(enriched, [], 'agy', true).allModels.map((m) => m.id)
    ).toEqual(['local-ollama/llama3.3']);

    // Search by model ID slug
    expect(
      modelSelection(enriched, [], 'local-ollama/llama', true).allModels.map(
        (m) => m.id
      )
    ).toEqual(['local-ollama/llama3.3']);
  });

  it('keeps built-in models separate from custom provider options even when a custom provider is named Anthropic', () => {
    const customNamedAnthropic: ProviderInstanceView = {
      ...CLAUDE_PROXY,
      slug: 'my-anthropic',
      displayName: 'Anthropic',
      defaultModelId: 'claude-sonnet-4-6',
      customModels: [{ id: 'claude-sonnet-4-6', label: 'Sonnet 4.6 Proxy' }],
    };
    const merged = mergeCatalogModelOptions(
      [{ id: 'anthropic/claude-sonnet-5-5', label: 'Sonnet 5.5' }],
      providerInstancesToCatalogOptions([customNamedAnthropic])
    );

    const catalog = buildModelCatalog(merged, true);
    const customGroups = catalog.providers
      .map((group) => ({
        ...group,
        options: group.options.filter(isCustomProviderOption),
      }))
      .filter((group) => group.options.length > 0);

    expect(customGroups).toHaveLength(1);
    expect(customGroups[0]?.label).toBe('Anthropic');
    expect(customGroups[0]?.options.map((option) => option.id)).toEqual([
      'my-anthropic/claude-sonnet-4-6',
    ]);
  });
});
