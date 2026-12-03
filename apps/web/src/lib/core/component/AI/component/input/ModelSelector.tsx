import {
  DEFAULT_MODEL,
  isBuiltInModel,
  isWorkspaceModelId,
  MODEL_PRETTYNAME,
  Model,
  PAID_MODELS,
  type TModel,
  type WorkspaceModelId,
} from '@core/component/AI/constant';
import { modelLabel } from '@core/component/AI/constant/model-label';
import { useOptionalSettingsState } from '@core/constant/SettingsState';
import { isMobile } from '@core/mobile/isMobile';
import { virtualKeyboardVisible } from '@core/mobile/virtualKeyboard';
import SlidersHorizontalIcon from '@icon/system/regular/sliders-horizontal.svg';
import { useOptionalProvidersQuery } from '@queries/auth/providers';
import { cn } from '@ui';
import { createMemo } from 'solid-js';
import { ModelCatalogPicker } from './ModelCatalogPicker';
import {
  type CatalogModelOption,
  mergeCatalogModelOptions,
  providerInstancesToCatalogOptions,
} from './modelCatalog';

/** A model and whether the current user may select it. */
export type ModelOption = { id: WorkspaceModelId; available: boolean };

type ModelSelectorProps = {
  selectedModel?: WorkspaceModelId;
  /** Built-in models to list. Defaults to all models; enabled custom providers merge in automatically. */
  models?: ModelOption[];
  onSelect: (model: WorkspaceModelId) => void;
  /** Collapse the trigger to just the provider icon (narrow inputs). */
  compact?: boolean;
};

const ALL_AVAILABLE: ModelOption[] = PAID_MODELS.map((id) => ({
  id,
  available: true,
}));

const MODEL_DESCRIPTION: Record<TModel, string> = {
  [Model.sonnet55]: 'Everyday writing, coding, and questions',
  [Model.opus55]: 'Complex tasks and deeper analysis',
  [Model.haiku55]: 'Quick answers and lighter tasks',
  [Model.gpt6Astra]: 'Frontier reasoning for the hardest problems',
  [Model.gpt62Sol]: 'Balanced reasoning, coding, and speed',
  [Model.gpt6Luna]: 'Fast help with everyday tasks',
  [Model.gemini4Hydrogen]: 'Fast answers over data and documents',
};

/**
 * Chat's model selector: the shared catalog over built-in models plus any
 * enabled user-configured provider instances (`<slug>/<model-id>`).
 */
export function ModelSelector(props: ModelSelectorProps) {
  const providersQuery = useOptionalProvidersQuery();
  const settingsState = useOptionalSettingsState();
  const model = () => props.selectedModel ?? DEFAULT_MODEL;

  const builtInOptions = createMemo<CatalogModelOption[]>(() =>
    (props.models && props.models.length > 0
      ? props.models
      : ALL_AVAILABLE
    ).map((option) => {
      if (isBuiltInModel(option.id)) {
        return {
          id: option.id,
          label: MODEL_PRETTYNAME[option.id],
          description: MODEL_DESCRIPTION[option.id],
        };
      }
      return {
        id: option.id,
        label: modelLabel(option.id),
      };
    })
  );

  const customProviderOptions = createMemo<CatalogModelOption[]>(() =>
    providersQuery.isSuccess && !providersQuery.isPlaceholderData
      ? providerInstancesToCatalogOptions(providersQuery.data.instances)
      : []
  );

  const options = createMemo(() =>
    mergeCatalogModelOptions(builtInOptions(), customProviderOptions())
  );

  const selectedLabel = () => {
    const current = model();
    const match = options().find((option) => option.id === current);
    if (match) return match.label;
    return isBuiltInModel(current)
      ? MODEL_PRETTYNAME[current]
      : modelLabel(current);
  };

  return (
    <ModelCatalogPicker
      value={model()}
      options={options()}
      onSelect={(id) => {
        if (
          options().some((option) => option.id === id) &&
          isWorkspaceModelId(id)
        ) {
          props.onSelect(id);
        }
      }}
      compact={props.compact || isMobile()}
      triggerLabel={selectedLabel()}
      ariaLabel={`Choose model, ${selectedLabel()}`}
      placement="top-end"
      footer={
        settingsState
          ? (close) => (
              <button
                type="button"
                class="flex min-h-8 touch:min-h-11 w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm text-ink-muted transition-colors hover:bg-hover hover:text-ink focus-visible:bg-hover focus-visible:text-ink outline-none"
                onClick={() => {
                  close();
                  settingsState.openSettings('Harness');
                }}
              >
                <SlidersHorizontalIcon class="size-3.5 shrink-0" />
                <span class="min-w-0 flex-1 truncate">Manage providers</span>
              </button>
            )
          : undefined
      }
      triggerClass={cn(
        'h-8 w-auto gap-1.5 border-0 px-2 text-sm text-ink-subtle hover:bg-hover',
        'not-touch:h-[33.75px] not-touch:text-base not-touch:gap-[5.625px] not-touch:px-[7.5px] not-touch:light-mode:text-composer-placeholder not-touch:light-mode:font-normal',
        props.compact && 'not-touch:p-[3.75px]',
        isMobile() &&
          'touch:min-h-11 touch:min-w-11 justify-center rounded-full',
        isMobile() && !virtualKeyboardVisible() && 'hidden'
      )}
    />
  );
}
