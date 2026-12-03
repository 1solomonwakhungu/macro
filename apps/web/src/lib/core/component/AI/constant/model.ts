import OpenAiIcon from '@core/component/AI/assets/openai.svg';
import ClaudeIcon from '@icon/wide-claude.svg';
import GoogleIcon from '@phosphor-fill/google-logo-fill.svg';
import { FreeTierModel } from '@service-cognition/generated/schemas/freeTierModel';

/**
 * Frontend-owned set of model ids. These are the `provider/model` ids the
 * backend router expects as plain strings (the provider segment is how routing
 * picks the provider) — the backend `AgentModel` enum is intentionally not
 * exposed to the frontend. Reference these constants instead of hardcoding
 * strings.
 *
 * Sonnet 5.5, Opus 5.5 and Haiku 5.5 are the current Anthropic generation,
 * GPT-6 Astra, GPT-6.2 Sol and GPT-6 Luna the current OpenAI one, and Gemini 4
 * Hydrogen the current Google one. A persisted
 * chat on a retired model opens on its replacement ({@link RETIRED_MODELS});
 * other ids that are absent here fall back to the default.
 */
export const Model = {
  sonnet55: 'anthropic/claude-sonnet-5-5',
  opus55: 'anthropic/claude-opus-5-5',
  haiku55: 'anthropic/claude-haiku-5-5',
  gpt6Astra: 'openai/gpt-6-astra',
  gpt62Sol: 'openai/gpt-6.2-sol',
  gpt6Luna: 'openai/gpt-6-luna',
  gemini4Hydrogen: 'google/gemini-4-hydrogen',
} as const;

// `Model` is both a value (the const above) and a type (the union of api ids).
export type Model = (typeof Model)[keyof typeof Model];
/** Alias kept for existing call sites. */
export type TModel = Model;

/** A custom user-configured provider model id (`<provider-slug>/<model-id>`). */
export type CustomProviderModelId = `${string}/${string}`;

/** Any workspace-routable model id: a built-in Model or a custom provider model. */
export type WorkspaceModelId = TModel | CustomProviderModelId;

const BUILT_IN_MODEL_IDS: ReadonlySet<string> = new Set(Object.values(Model));
const BUILT_IN_GATEWAY_SLUGS: ReadonlySet<string> = new Set([
  'anthropic',
  'openai',
  'google',
]);

export function isBuiltInModel(id: string | null | undefined): id is TModel {
  return Boolean(id && BUILT_IN_MODEL_IDS.has(id));
}

/**
 * Whether `id` is a custom provider-qualified model id (`<slug>/<model-id>`).
 * Excludes built-in `Model` ids, retired built-in ids, and built-in gateway
 * prefixes (`anthropic`, `openai`, `google`) so unknown/retired gateway ids
 * like `openai/gpt-4o` are never treated as custom providers.
 */
export function isCustomProviderModelId(
  id: string | null | undefined
): id is CustomProviderModelId {
  if (!id || BUILT_IN_MODEL_IDS.has(id) || Object.hasOwn(RETIRED_MODELS, id)) {
    return false;
  }
  const slash = id.indexOf('/');
  if (slash <= 0 || slash === id.length - 1) return false;
  const slug = id.slice(0, slash);
  if (BUILT_IN_GATEWAY_SLUGS.has(slug)) return false;
  const modelId = id.slice(slash + 1).trim();
  return /^[a-z0-9][a-z0-9_-]{0,63}$/.test(slug) && modelId.length > 0;
}

export function isWorkspaceModelId(
  id: string | null | undefined
): id is WorkspaceModelId {
  return isBuiltInModel(id) || isCustomProviderModelId(id);
}

/**
 * Retired model ids and the model each one became. Mirrors the backend's
 * `chat::domain::models::RETIRED_MODELS`, which upgrades the same ids when a
 * stale client sends one; this copy lets saved chats and drafts open on the
 * replacement instead of the default.
 */
export const RETIRED_MODELS: Readonly<Record<string, TModel>> = {
  'anthropic/claude-haiku-4-5': Model.haiku55,
  'openai/gpt-6.1-sol': Model.gpt62Sol,
  'openai/gpt-5.6': Model.gpt62Sol,
  'openai/gpt-5.5': Model.gpt62Sol,
  'openai/gpt-5.6-mini': Model.gpt6Luna,
  'openai/gpt-5-mini': Model.gpt6Luna,
  'google/gemini-3.8-flash': Model.gemini4Hydrogen,
};

type ExhaustiveMap = {
  [K in TModel]: any;
};

export const MODEL_PRETTYNAME: ExhaustiveMap = {
  'anthropic/claude-sonnet-5-5': 'Sonnet 5.5',
  'anthropic/claude-opus-5-5': 'Opus 5.5',
  'anthropic/claude-haiku-5-5': 'Haiku 5.5',
  'openai/gpt-6-astra': 'GPT-6 Astra',
  'openai/gpt-6.2-sol': 'GPT-6.2 Sol',
  'openai/gpt-6-luna': 'GPT-6 Luna',
  'google/gemini-4-hydrogen': 'Gemini 4 Hydrogen',
} as const;

export const MODEL_PROVIDER_ICON: ExhaustiveMap = {
  'anthropic/claude-sonnet-5-5': ClaudeIcon,
  'anthropic/claude-opus-5-5': ClaudeIcon,
  'anthropic/claude-haiku-5-5': ClaudeIcon,
  'openai/gpt-6-astra': OpenAiIcon,
  'openai/gpt-6.2-sol': OpenAiIcon,
  'openai/gpt-6-luna': OpenAiIcon,
  'google/gemini-4-hydrogen': GoogleIcon,
};

/** Default model for paid users. */
export const DEFAULT_MODEL: TModel = Model.sonnet55;

/**
 * Models a free user may select, generated from the backend's free tier
 * (`chat::domain::models::FREE_MODEL`). Every other model is paid-only: the
 * backend rejects it with a 403, and the selector shows it locked, where
 * selecting one opens the paywall.
 */
export const FREE_MODELS: readonly TModel[] = Object.values(FreeTierModel);

/**
 * Default model for free users, and the model for AI that runs for every plan
 * without a model choice (e.g. Home suggestions).
 */
export const FREE_DEFAULT_MODEL: TModel = FREE_MODELS[0];

/** Models a paid user may select. */
export const PAID_MODELS: readonly TModel[] = Object.values(Model);

/**
 * Model for database AI: question answering, the database assistant, and chats
 * opened from a database. Available on both free and paid plans.
 */
export const DATABASE_MODEL: TModel = FREE_DEFAULT_MODEL;

/** The default model (all models are unlocked without plan gating). */
export function defaultModelForPlan(_hasPaidAccess = true): TModel {
  return DEFAULT_MODEL;
}

/** The selectable models (all models are unlocked without plan gating). */
export function modelsForPlan(_hasPaidAccess = true): readonly TModel[] {
  return PAID_MODELS;
}

/** {@link DATABASE_MODEL} when available, else the default model. */
export function databaseModelForPlan(_hasPaidAccess = true): TModel {
  return PAID_MODELS.includes(DATABASE_MODEL) ? DATABASE_MODEL : DEFAULT_MODEL;
}

/** Provider serving each model — mirrors the backend `provider` field. */
export const MODEL_PROVIDER: ExhaustiveMap = {
  'anthropic/claude-sonnet-5-5': 'anthropic',
  'anthropic/claude-opus-5-5': 'anthropic',
  'anthropic/claude-haiku-5-5': 'anthropic',
  'openai/gpt-6-astra': 'openai',
  'openai/gpt-6.2-sol': 'openai',
  'openai/gpt-6-luna': 'openai',
  'google/gemini-4-hydrogen': 'google',
} as const;

/** Options for {@link alternateProviderModel}. */
export type AlternateProviderModelOptions = {
  /**
   * The user's available models (in display order). The suggestion is drawn
   * only from these so we never propose a model the user can't use. When
   * omitted/empty, the full static model list is used.
   */
  candidates?: readonly TModel[];
  /**
   * Providers known to be failing this session. The suggestion avoids all of
   * them — so once Anthropic *and* OpenAI have failed we stop bouncing the user
   * between them and return `undefined` instead.
   */
  failedProviders?: Iterable<string>;
};

/**
 * Pick a model from a provider other than `current`'s — and other than any
 * provider already known to be failing this session — for recovering from a
 * provider outage. Returns `undefined` when no accessible model on a healthy
 * provider remains.
 */
export function alternateProviderModel(
  current: TModel,
  options?: AlternateProviderModelOptions
): TModel | undefined {
  // Exclude the current provider (always switch *away* from it) plus every
  // provider that has already failed this session.
  const excluded = new Set<string>(options?.failedProviders ?? []);
  excluded.add(MODEL_PROVIDER[current]);

  const candidates = options?.candidates;
  const pool = candidates && candidates.length > 0 ? candidates : PAID_MODELS;
  return pool.find((id) => !excluded.has(MODEL_PROVIDER[id]));
}

/** The model a saved id now means: a retired id's replacement, else the id. */
export function currentModelId(id: string): string {
  return Object.hasOwn(RETIRED_MODELS, id) ? RETIRED_MODELS[id] : id;
}
