import { describe, expect, it } from 'vitest';
import {
  parseModel,
  parseWorkspaceModel,
  resolveChatInputModel,
} from '../util/parse';
import {
  alternateProviderModel,
  DATABASE_MODEL,
  DEFAULT_MODEL,
  databaseModelForPlan,
  defaultModelForPlan,
  FREE_DEFAULT_MODEL,
  isCustomProviderModelId,
  isWorkspaceModelId,
  MODEL_PRETTYNAME,
  MODEL_PROVIDER,
  Model,
  modelsForPlan,
  PAID_MODELS,
  RETIRED_MODELS,
  type TModel,
} from './model';

const PROVIDER_OF = (m: TModel) => MODEL_PROVIDER[m];

describe('modelsForPlan / defaultModelForPlan', () => {
  it('unlocks every picker model and uses the default model regardless of plan flag', () => {
    for (const hasPaid of [true, false]) {
      const models = modelsForPlan(hasPaid);
      expect(models).toEqual(PAID_MODELS);
      expect(models).toEqual(Object.values(Model));
      expect(DEFAULT_MODEL).toBe(Model.sonnet55);
      expect(defaultModelForPlan(hasPaid)).toBe(DEFAULT_MODEL);
    }
  });

  it('offers only the current Anthropic generation', () => {
    const anthropic = Object.values(Model).filter(
      (id) => MODEL_PROVIDER[id] === 'anthropic'
    );
    expect(anthropic).toEqual([Model.sonnet55, Model.opus55, Model.haiku55]);
    expect(MODEL_PRETTYNAME[Model.sonnet55]).toBe('Sonnet 5.5');
    expect(MODEL_PRETTYNAME[Model.opus55]).toBe('Opus 5.5');
  });

  it('offers only the current OpenAI generation', () => {
    const openai = Object.values(Model).filter(
      (id) => MODEL_PROVIDER[id] === 'openai'
    );
    expect(openai).toEqual([Model.gpt6Astra, Model.gpt62Sol, Model.gpt6Luna]);
  });
});

describe('databaseModelForPlan', () => {
  it('asks a paid plan for the database model', () => {
    expect(databaseModelForPlan(true)).toBe(DATABASE_MODEL);
  });

  it('asks a free plan for its own model, which the service allows', () => {
    expect(databaseModelForPlan(false)).toBe(FREE_DEFAULT_MODEL);
  });
});

describe('parseModel', () => {
  it('passes through known model ids', () => {
    for (const id of Object.values(Model)) {
      expect(parseModel(id)).toBe(id);
    }
  });

  it('opens a retired model on its replacement', () => {
    expect(parseModel('anthropic/claude-haiku-4-5')).toBe(Model.haiku55);
    expect(parseModel('openai/gpt-6.1-sol')).toBe(Model.gpt62Sol);
    expect(parseModel('openai/gpt-5.6')).toBe(Model.gpt62Sol);
    expect(parseModel('openai/gpt-5.5')).toBe(Model.gpt62Sol);
    expect(parseModel('openai/gpt-5.6-mini')).toBe(Model.gpt6Luna);
    expect(parseModel('openai/gpt-5-mini')).toBe(Model.gpt6Luna);
    expect(parseModel('google/gemini-3.8-flash')).toBe(Model.gemini4Hydrogen);
    for (const replacement of Object.values(RETIRED_MODELS)) {
      expect(PAID_MODELS).toContain(replacement);
    }
  });

  it('rejects unknown / empty values so callers can fall back to a default', () => {
    expect(parseModel('anthropic/claude-sonnet-5')).toBeUndefined(); // retired id
    expect(parseModel('anthropic/claude-opus-5')).toBeUndefined(); // retired id
    expect(parseModel('anthropic/claude-fable-5-1')).toBeUndefined(); // retired id
    expect(parseModel('gpt-5.6')).toBeUndefined(); // unprefixed / legacy
    expect(parseModel('not-a-model')).toBeUndefined();
    expect(parseModel('')).toBeUndefined();
    expect(parseModel(null)).toBeUndefined();
    expect(parseModel(undefined)).toBeUndefined();
  });

  it('recognizes custom provider <slug>/<model-id> workspace model ids without treating built-in or retired ids as custom', () => {
    expect(isCustomProviderModelId('claude-proxy/claude-sonnet-4-5')).toBe(
      true
    );
    expect(isCustomProviderModelId('local_ollama/llama3.3:70b')).toBe(true);
    expect(isWorkspaceModelId('claude-proxy/claude-sonnet-4-5')).toBe(true);
    expect(isWorkspaceModelId(Model.sonnet55)).toBe(true);

    expect(isCustomProviderModelId(Model.sonnet55)).toBe(false);
    expect(isCustomProviderModelId('openai/gpt-5.6-mini')).toBe(false);
    expect(isCustomProviderModelId('openai/gpt-4o')).toBe(false);
    expect(isCustomProviderModelId('anthropic/claude-sonnet-5')).toBe(false);
    expect(isCustomProviderModelId('google/unknown')).toBe(false);
    expect(isCustomProviderModelId('no-slash')).toBe(false);
    expect(isCustomProviderModelId('UPPER/model')).toBe(false);
    expect(isCustomProviderModelId('slug/')).toBe(false);
    expect(isCustomProviderModelId('/model')).toBe(false);

    expect(parseWorkspaceModel('claude-proxy/claude-sonnet-4-6')).toBe(
      'claude-proxy/claude-sonnet-4-6'
    );
    expect(parseWorkspaceModel('openai/gpt-4o')).toBeUndefined();
    expect(parseWorkspaceModel('anthropic/claude-sonnet-5')).toBeUndefined();
    expect(
      resolveChatInputModel('claude-proxy/claude-sonnet-4-6', undefined)
    ).toBe('claude-proxy/claude-sonnet-4-6');
    expect(resolveChatInputModel('openai/gpt-4o', undefined)).toBe(
      DEFAULT_MODEL
    );
  });
});

describe('alternateProviderModel', () => {
  it('offers an alternate provider model when the current provider fails', () => {
    expect(
      alternateProviderModel(Model.gemini4Hydrogen, {
        candidates: modelsForPlan(false),
      })
    ).toBe(Model.sonnet55);
  });

  it('always suggests a model from a different provider than the current one', () => {
    for (const current of Object.values(Model)) {
      const alt = alternateProviderModel(current);
      expect(alt).toBeDefined();
      expect(PROVIDER_OF(alt!)).not.toBe(PROVIDER_OF(current));
    }
  });

  it('only ever suggests a model the user has access to (stays within candidates)', () => {
    // Candidates model the user's accessible models. The suggestion must be
    // one of them, never a model outside the accessible set.
    const candidates: TModel[] = [Model.sonnet55, Model.gpt6Luna];
    const alt = alternateProviderModel(Model.opus55, { candidates });
    expect(candidates).toContain(alt);
    expect(PROVIDER_OF(alt!)).toBe('openai'); // the only different-provider candidate
  });

  it('returns undefined when no accessible model uses a different provider', () => {
    // User is on OpenAI but the only accessible model is also OpenAI — there is
    // no provider to fall back to.
    expect(
      alternateProviderModel(Model.gpt62Sol, { candidates: [Model.gpt6Luna] })
    ).toBeUndefined();
    // Likewise when every candidate shares the current (Anthropic) provider.
    expect(
      alternateProviderModel(Model.opus55, {
        candidates: [Model.sonnet55],
      })
    ).toBeUndefined();
  });

  it('remembers failures within a session, never re-suggesting a downed provider', () => {
    // Simulate a session where providers fail one after another. The caller
    // accumulates failed providers; the suggestion must avoid all of them, not
    // just the current model's provider.
    const candidates = [...Object.values(Model)] as TModel[];
    const failedProviders = new Set<string>();
    let current: TModel = Model.opus55; // anthropic

    // Anthropic has an outage → suggest a different provider.
    failedProviders.add(PROVIDER_OF(current));
    const first = alternateProviderModel(current, {
      candidates,
      failedProviders,
    });
    expect(first).toBeDefined();
    expect(PROVIDER_OF(first!)).toBe('openai');
    current = first!;

    // OpenAI then also fails → Google is the only provider left.
    failedProviders.add(PROVIDER_OF(current));
    const second = alternateProviderModel(current, {
      candidates,
      failedProviders,
    });
    expect(PROVIDER_OF(second!)).toBe('google');
    current = second!;

    // Google fails too → no un-failed provider is left, so we must NOT bounce
    // the user back to Anthropic (which already failed this session).
    failedProviders.add(PROVIDER_OF(current));
    const third = alternateProviderModel(current, {
      candidates,
      failedProviders,
    });
    expect(third).toBeUndefined();
  });

  it('still avoids the current provider when no failures are recorded', () => {
    const alt = alternateProviderModel(Model.opus55, {
      candidates: [...Object.values(Model)] as TModel[],
      failedProviders: new Set(),
    });
    expect(PROVIDER_OF(alt!)).toBe('openai');
  });
});
