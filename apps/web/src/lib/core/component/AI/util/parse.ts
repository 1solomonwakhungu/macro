import {
  currentModelId,
  DEFAULT_MODEL,
  isCustomProviderModelId,
  Model,
  type TModel,
  type WorkspaceModelId,
} from '../constant/model';

const MODEL_IDS: readonly string[] = Object.values(Model);

/** A catalog model id (a retired id reads as its replacement), or `undefined`. */
export const parseModel = (
  value: string | null | undefined
): TModel | undefined => {
  if (!value) return undefined;
  const id = currentModelId(value);
  return MODEL_IDS.includes(id) ? (id as TModel) : undefined;
};

/**
 * A built-in catalog model id (with retired ids upgraded) or a custom
 * `<slug>/<model-id>` provider model id (excluding built-in gateway slugs
 * `anthropic`, `openai`, and `google` so unknown/retired gateway ids still
 * fall back cleanly).
 */
export const parseWorkspaceModel = (
  value: string | null | undefined
): WorkspaceModelId | undefined => {
  if (!value) return undefined;
  const builtIn = parseModel(value);
  if (builtIn) return builtIn;
  const trimmed = value.trim();
  return isCustomProviderModelId(trimmed) ? trimmed : undefined;
};

/** The selected model for a saved chat: draft, supported server/custom model, default. */
export function resolveChatInputModel(
  serverModel: string | null | undefined,
  draftModel?: WorkspaceModelId
): WorkspaceModelId {
  return draftModel ?? parseWorkspaceModel(serverModel) ?? DEFAULT_MODEL;
}
