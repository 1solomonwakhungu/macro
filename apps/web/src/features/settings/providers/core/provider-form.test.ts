import type { MacrodProviderSummary } from '@macro/tauri/macrod';
import type { ProviderInstanceView } from '@service-auth/providers-types';
import { describe, expect, it } from 'vitest';
import {
  applyBaseUrlChange,
  applyHarnessChange,
  buildCreateProviderPayload,
  buildMacrodSyncPayload,
  buildUpdateProviderPayload,
  createEmptyProviderFormDraft,
  draftFromProviderInstance,
  filterAcpRegistryAgents,
  formatCustomArgs,
  HARNESS_SELECT_OPTIONS,
  inferApiProtocol,
  isPrivateOrLoopbackUrl,
  mergeAcpRegistryCatalog,
  normalizeDiscoveredModels,
  parseCustomArgs,
  resolveModelDiscoveryStrategy,
  upsertProviderInstance,
  validateProviderBaseUrl,
  validateProviderDraft,
} from './provider-form';

const SAVED_PROXY: ProviderInstanceView = {
  id: '11111111-1111-4111-8111-111111111111',
  slug: 'claude-proxy',
  displayName: 'Claude Proxy',
  providerKind: 'custom-provider',
  harness: { kind: 'claude-code' },
  apiProtocol: 'anthropic',
  baseUrl: 'https://proxy.example.com/anthropic',
  hasApiKey: true,
  apiKeyHint: '••••9012',
  envVars: { ANTHROPIC_BETA: 'interleaved-thinking' },
  secretEnvKeys: ['PROXY_TOKEN'],
  acpRegistryId: null,
  customCommand: null,
  customArgs: [],
  defaultModelId: 'claude-sonnet-4-5',
  customModels: [
    { id: 'claude-sonnet-4-5', label: 'Sonnet 4.5' },
    { id: 'claude-opus-4-6', label: 'Opus 4.6' },
  ],
  enabled: true,
  isDefaultForWorkspaceAi: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
};

describe('provider-form defaults and harness switching', () => {
  it('defaults custom provider drafts to the Claude Code harness and Anthropic protocol', () => {
    const draft = createEmptyProviderFormDraft();
    expect(draft.providerKind).toBe('custom-provider');
    expect(draft.harnessType).toBe('claude-code');
    expect(draft.apiProtocol).toBe('anthropic');
    expect(draft.enabled).toBe(true);
    expect(draft.isDefaultForWorkspaceAi).toBe(false);
  });

  it('supports switching freely across all 8 harness variants and infers protocols until overridden', () => {
    expect(HARNESS_SELECT_OPTIONS.map((opt) => opt.value)).toEqual([
      'claude-code',
      'antigravity',
      'codex',
      'opencode',
      'hermes',
      'pi',
      'acp-registry',
      'custom-acp',
    ]);

    let draft = createEmptyProviderFormDraft();
    draft = applyHarnessChange(draft, 'antigravity');
    expect(draft.apiProtocol).toBe('google');

    draft = applyHarnessChange(draft, 'codex');
    expect(draft.apiProtocol).toBe('openai-responses');

    draft = applyHarnessChange(draft, 'opencode');
    expect(draft.apiProtocol).toBe('openai-compatible');

    draft = applyHarnessChange(draft, 'hermes');
    expect(draft.apiProtocol).toBe('openai-compatible');

    draft = applyHarnessChange(draft, 'pi');
    expect(draft.apiProtocol).toBe('openai-compatible');

    draft = applyHarnessChange(draft, 'acp-registry');
    expect(draft.providerKind).toBe('acp-registry');

    draft = applyHarnessChange(draft, 'custom-acp');
    expect(draft.providerKind).toBe('custom-provider');

    // Manual protocol choice sticks across harness switches.
    draft = { ...draft, apiProtocol: 'anthropic', protocolManuallySet: true };
    draft = applyHarnessChange(draft, 'codex');
    expect(draft.apiProtocol).toBe('anthropic');
  });

  it('auto-infers protocol from recognizable provider URLs', () => {
    expect(
      inferApiProtocol('https://openrouter.ai/api/v1', 'claude-code')
    ).toBe('openai-compatible');
    expect(inferApiProtocol('http://localhost:11434/v1', 'claude-code')).toBe(
      'openai-compatible'
    );
    expect(
      inferApiProtocol(
        'https://generativelanguage.googleapis.com/v1beta',
        'claude-code'
      )
    ).toBe('google');
    expect(inferApiProtocol('https://api.openai.com/v1', 'codex')).toBe(
      'openai-responses'
    );
    expect(inferApiProtocol('https://api.openai.com/v1', 'opencode')).toBe(
      'openai-compatible'
    );
    expect(
      inferApiProtocol('https://proxy.example.com/v1/messages', 'opencode')
    ).toBe('anthropic');

    const draft = applyBaseUrlChange(
      createEmptyProviderFormDraft(),
      'https://openrouter.ai/api/v1'
    );
    expect(draft.apiProtocol).toBe('openai-compatible');
  });

  it('pre-fills ACP Registry drafts cleanly', () => {
    const draft = createEmptyProviderFormDraft({
      kind: 'acp-registry',
      agent: { id: 'goose', name: 'Goose' },
    });
    expect(draft.providerKind).toBe('acp-registry');
    expect(draft.harnessType).toBe('acp-registry');
    expect(draft.acpRegistryAgentId).toBe('goose');
    expect(draft.displayName).toBe('Goose');
  });
});

describe('URL validation and private host detection', () => {
  it('accepts empty or valid http/https base URLs and rejects userinfo, query, and fragment', () => {
    expect(validateProviderBaseUrl('')).toBeNull();
    expect(validateProviderBaseUrl('https://openrouter.ai/api/v1')).toBeNull();
    expect(validateProviderBaseUrl('http://localhost:11434/v1')).toBeNull();

    expect(validateProviderBaseUrl('ftp://example.com')).toMatch(/http/);
    expect(validateProviderBaseUrl('not a url')).toMatch(/valid/);
    expect(
      validateProviderBaseUrl('https://user:pass@proxy.example.com/v1')
    ).toMatch(/userinfo/);
    expect(
      validateProviderBaseUrl('https://proxy.example.com/v1?key=secret')
    ).toMatch(/query/);
    expect(
      validateProviderBaseUrl('https://proxy.example.com/v1#section')
    ).toMatch(/fragment/);
  });

  it('detects loopback and private LAN hosts for desktop discovery routing', () => {
    expect(isPrivateOrLoopbackUrl('http://localhost:11434/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://127.0.0.1:8080/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://[::1]:11434/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://192.168.1.50:1234/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://10.0.0.8:8000/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://172.16.4.2:8000/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://100.80.1.2:8000/v1')).toBe(true);
    expect(isPrivateOrLoopbackUrl('http://ollama.local:11434')).toBe(true);

    expect(isPrivateOrLoopbackUrl('https://openrouter.ai/api/v1')).toBe(false);
    expect(isPrivateOrLoopbackUrl('https://api.anthropic.com')).toBe(false);
    expect(isPrivateOrLoopbackUrl('https://172.32.0.1/v1')).toBe(false);
  });

  it('routes model discovery to desktop macrod, saved backend, or unsaved backend', () => {
    // Desktop + localhost -> desktop macrod
    expect(
      resolveModelDiscoveryStrategy({
        draft: {
          baseUrl: 'http://localhost:11434/v1',
          apiProtocol: 'openai-compatible',
          apiKey: '',
          clearApiKey: false,
        },
        isDesktop: true,
      })
    ).toEqual({
      kind: 'desktop-macrod',
      baseUrl: 'http://localhost:11434/v1',
      apiProtocol: 'openai-compatible',
      apiKey: undefined,
    });

    // Saved provider with unchanged URL/protocol and existing stored key -> backend-saved
    expect(
      resolveModelDiscoveryStrategy({
        draft: {
          baseUrl: SAVED_PROXY.baseUrl!,
          apiProtocol: SAVED_PROXY.apiProtocol,
          apiKey: '',
          clearApiKey: false,
        },
        original: SAVED_PROXY,
        isDesktop: true,
      })
    ).toEqual({
      kind: 'backend-saved',
      providerId: SAVED_PROXY.id,
    });

    // Saved provider with a new typed API key -> backend-unsaved using the new key
    expect(
      resolveModelDiscoveryStrategy({
        draft: {
          baseUrl: SAVED_PROXY.baseUrl!,
          apiProtocol: SAVED_PROXY.apiProtocol,
          apiKey: 'sk-new-key',
          clearApiKey: false,
        },
        original: SAVED_PROXY,
        isDesktop: false,
      })
    ).toEqual({
      kind: 'backend-unsaved',
      baseUrl: SAVED_PROXY.baseUrl!,
      apiProtocol: SAVED_PROXY.apiProtocol,
      apiKey: 'sk-new-key',
    });

    // Saved provider with edited URL -> backend-unsaved
    expect(
      resolveModelDiscoveryStrategy({
        draft: {
          baseUrl: 'https://other.example.com/v1',
          apiProtocol: 'anthropic',
          apiKey: '',
          clearApiKey: false,
        },
        original: SAVED_PROXY,
        isDesktop: false,
      })
    ).toEqual({
      kind: 'backend-unsaved',
      baseUrl: 'https://other.example.com/v1',
      apiProtocol: 'anthropic',
      apiKey: undefined,
    });
  });

  it('normalizes both camelCase backend and snake_case macrod discovered models', () => {
    expect(
      normalizeDiscoveredModels([
        { id: 'llama3.3', display_name: 'Llama 3.3', owned_by: 'ollama' },
        { id: 'llama3.3', displayName: 'Duplicate' },
        { id: 'qwen3-coder', displayName: 'Qwen 3 Coder', ownedBy: 'qwen' },
      ])
    ).toEqual([
      { id: 'llama3.3', displayName: 'Llama 3.3', ownedBy: 'ollama' },
      { id: 'qwen3-coder', displayName: 'Qwen 3 Coder', ownedBy: 'qwen' },
    ]);
  });
});

describe('payload building, custom args, and desktop sync', () => {
  it('parses and formats quoted, space-separated, and comma-separated custom ACP args', () => {
    expect(parseCustomArgs('--stdio, --model "claude 4" --flag')).toEqual([
      '--stdio',
      '--model',
      'claude 4',
      '--flag',
    ]);
    expect(formatCustomArgs(['--stdio', 'hello world'])).toBe(
      '--stdio "hello world"'
    );
  });

  it('validates required fields for custom-acp, acp-registry, and env var keys', () => {
    const acpErrors = validateProviderDraft({
      ...createEmptyProviderFormDraft(),
      displayName: 'Missing Agent',
      harnessType: 'acp-registry',
      acpRegistryAgentId: '   ',
    });
    expect(acpErrors.acpRegistryAgentId).toBeTruthy();

    const customErrors = validateProviderDraft({
      ...createEmptyProviderFormDraft(),
      displayName: 'Missing Cmd',
      harnessType: 'custom-acp',
      customCommand: '',
      envRows: [{ id: '1', key: 'BAD KEY', value: 'x', isSecret: false }],
    });
    expect(customErrors.customCommand).toBeTruthy();
    expect(customErrors.envVars).toBeTruthy();
  });

  it('builds create payloads separating plain envVars from secretEnvVars and deduplicating models', () => {
    const draft = {
      ...createEmptyProviderFormDraft(),
      displayName: '  Claude Proxy  ',
      baseUrl: ' https://proxy.example.com/v1 ',
      apiKey: ' sk-proxy-secret ',
      models: [
        { id: 'claude-sonnet-4-5', label: 'Sonnet 4.5' },
        { id: 'claude-sonnet-4-5', label: 'Duplicate' },
      ],
      defaultModelId: 'claude-sonnet-4-5',
      envRows: [
        { id: '1', key: 'PUBLIC_FLAG', value: '1', isSecret: false },
        { id: '2', key: 'SECRET_HEADER', value: 'tok_123', isSecret: true },
      ],
      isDefaultForWorkspaceAi: true,
    };

    expect(buildCreateProviderPayload(draft)).toEqual({
      slug: undefined,
      displayName: 'Claude Proxy',
      providerKind: 'custom-provider',
      harness: { kind: 'claude-code' },
      apiProtocol: 'anthropic',
      baseUrl: 'https://proxy.example.com/v1',
      apiKey: 'sk-proxy-secret',
      envVars: { PUBLIC_FLAG: '1' },
      secretEnvVars: { SECRET_HEADER: 'tok_123' },
      acpRegistryId: undefined,
      customCommand: undefined,
      customArgs: [],
      defaultModelId: 'claude-sonnet-4-5',
      customModels: [{ id: 'claude-sonnet-4-5', label: 'Sonnet 4.5' }],
      enabled: true,
      isDefaultForWorkspaceAi: true,
    });
  });

  it('builds partial update payloads with clearBaseUrl, clearApiKey, and removeSecretEnvKeys', () => {
    const edit = {
      ...draftFromProviderInstance(SAVED_PROXY),
      harnessType: 'antigravity' as const,
      baseUrl: '',
      clearApiKey: true,
      removedSecretEnvKeys: ['PROXY_TOKEN'],
      envRows: [
        { id: '1', key: 'ANTHROPIC_BETA', value: 'v2', isSecret: false },
        { id: '2', key: 'NEW_SECRET', value: 'shh', isSecret: true },
      ],
    };

    const payload = buildUpdateProviderPayload(edit, SAVED_PROXY);
    expect(payload.harness).toEqual({ kind: 'antigravity' });
    expect(payload.clearBaseUrl).toBe(true);
    expect(payload.baseUrl).toBeUndefined();
    expect(payload.clearApiKey).toBe(true);
    expect(payload.apiKey).toBeUndefined();
    expect(payload.envVars).toEqual({ ANTHROPIC_BETA: 'v2' });
    expect(payload.secretEnvVars).toEqual({ NEW_SECRET: 'shh' });
    expect(payload.removeSecretEnvKeys).toEqual(['PROXY_TOKEN']);
  });

  it('builds macrod sync payloads that preserve untouched local keys and clear disabled activeProvider', () => {
    const second: ProviderInstanceView = {
      ...SAVED_PROXY,
      id: '22222222-2222-4222-8222-222222222222',
      slug: 'local-ollama',
      displayName: 'Local Ollama',
      enabled: false,
    };

    const payload = buildMacrodSyncPayload([SAVED_PROXY, second], {
      updatedSlug: 'claude-proxy',
      apiKey: 'sk-fresh',
      existingActiveProvider: 'local-ollama',
    });

    // local-ollama is disabled, so activeProvider is cleared rather than failing validation.
    expect(payload.activeProvider).toBeNull();
    expect(payload.providers[0]?.apiKey).toBe('sk-fresh');
    // Untouched sibling omits apiKey so macrod preserves any local key on disk.
    expect(payload.providers[1]?.apiKey).toBeUndefined();
    expect(payload.providers[1]?.clearApiKey).toBeUndefined();
  });

  it('deduplicates provider instances on upsert and macrod sync, preserving secret env vars, slug renames, and defaultModelId parity', () => {
    const updatedProxy: ProviderInstanceView = {
      ...SAVED_PROXY,
      displayName: 'Claude Proxy v2',
      defaultModelId: 'claude-opus-4-6',
      customModels: [{ id: 'claude-sonnet-4-5', label: 'Sonnet 4.5' }],
      secretEnvKeys: ['PROXY_TOKEN', 'KEEP_SECRET'],
    };

    // Post-invalidation cache already containing the created/updated item never duplicates.
    const upserted = upsertProviderInstance(
      [SAVED_PROXY, updatedProxy],
      updatedProxy
    );
    expect(upserted).toHaveLength(1);
    expect(upserted[0]?.displayName).toBe('Claude Proxy v2');

    const localSnapshot: MacrodProviderSummary = {
      id: 'claude-proxy',
      display_name: 'Claude Proxy',
      harness: { kind: 'claude-code' },
      api_protocol: 'anthropic',
      base_url: 'https://proxy.example.com/v1',
      has_api_key: true,
      api_key_preview: '••••1234',
      env_vars: {
        ANTHROPIC_BETA: 'v1',
        PROXY_TOKEN: 'old-secret-token',
        KEEP_SECRET: 'keep-me-on-disk',
      },
      models: ['claude-sonnet-4-5'],
      default_model: 'claude-sonnet-4-5',
      enabled: true,
    };

    // Defensive dedupe by slug + defaultModelId prepended + secret env preservation & removal.
    const renamed: ProviderInstanceView = {
      ...updatedProxy,
      slug: 'claude-gateway',
      secretEnvKeys: ['KEEP_SECRET', 'ADDED_SECRET'],
    };
    const payload = buildMacrodSyncPayload([renamed, renamed], {
      updatedSlug: 'claude-gateway',
      previousSlug: 'claude-proxy',
      secretEnvVars: { ADDED_SECRET: 'brand-new-secret' },
      removeSecretEnvKeys: ['PROXY_TOKEN'],
      existingActiveProvider: 'claude-proxy',
      existingLocalProviders: [localSnapshot],
    });

    expect(payload.providers).toHaveLength(1);
    expect(payload.activeProvider).toBe('claude-gateway');
    expect(payload.providers[0]?.models).toEqual([
      'claude-opus-4-6',
      'claude-sonnet-4-5',
    ]);
    expect(payload.providers[0]?.envVars).toEqual({
      ANTHROPIC_BETA: 'interleaved-thinking',
      KEEP_SECRET: 'keep-me-on-disk',
      ADDED_SECRET: 'brand-new-secret',
    });

    // An unrelated edit on another provider also preserves existing secretEnvKeys on disk.
    const untouchedPayload = buildMacrodSyncPayload([SAVED_PROXY], {
      updatedSlug: 'other-provider',
      existingLocalProviders: [localSnapshot],
    });
    expect(untouchedPayload.providers[0]?.envVars).toEqual({
      ANTHROPIC_BETA: 'interleaved-thinking',
      PROXY_TOKEN: 'old-secret-token',
    });
  });

  it('merges desktop install status with backend ACP Registry entries and filters by search', () => {
    const merged = mergeAcpRegistryCatalog(
      {
        version: '1.0.0',
        agents: [
          {
            id: 'goose',
            name: 'Goose',
            version: '1.2.0',
            description: 'Open source coding agent',
            distributions: ['binary'],
          },
          {
            id: 'cline',
            name: 'Cline',
            version: '0.9.0',
            description: 'Autonomous coding CLI',
            distributions: ['npx'],
          },
        ],
      },
      {
        version: '1.0.0',
        agents: [
          {
            id: 'goose',
            name: 'Goose',
            version: '1.2.0',
            description: 'Open source coding agent',
            repository: null,
            website: null,
            icon: null,
            license: 'Apache-2.0',
            distributions: ['binary'],
            installed: true,
            installed_version: '1.2.0',
            install_dir: '/home/user/.macrod/tools/goose/1.2.0',
            command: '/home/user/.macrod/tools/goose/1.2.0/goose',
            args: ['acp'],
          },
        ],
      }
    );

    expect(merged).toHaveLength(2);
    expect(merged[0]).toMatchObject({ id: 'goose', installed: true });
    expect(merged[1]).toMatchObject({ id: 'cline', installed: false });
    expect(filterAcpRegistryAgents(merged, 'npx').map((a) => a.id)).toEqual([
      'cline',
    ]);
  });
});
