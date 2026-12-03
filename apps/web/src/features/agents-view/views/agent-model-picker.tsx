import { enrichCatalogOptionsWithProviders } from '@core/component/AI/component/input/modelCatalog';
import { modelLabel } from '@core/component/AI/constant/model-label';
import { useOptionalProvidersQuery } from '@queries/auth/providers';
import { createMemo } from 'solid-js';
import { MACRO_PERSONA_ID, type RosterAgent } from '../core/roster';
import { UnifiedModelSelector } from '../model-selector';
import { createComposerModels } from '../queries/composer-models';

/** Model-only hosts retain their draft/target ownership and omit effort and speed. */
export function AgentModelPicker(props: {
  agents: RosterAgent[];
  selected?: RosterAgent;
  modelOverride?: string;
  loading: boolean;
  onSelect: (agent: RosterAgent, model?: string) => void;
  onConnect: (agent: RosterAgent) => void;
  onCreate: () => void;
}) {
  const providersQuery = useOptionalProvidersQuery();
  const configuredProviders = createMemo(() =>
    providersQuery.isSuccess && !providersQuery.isPlaceholderData
      ? providersQuery.data.instances
      : []
  );
  const selectedCatalog = createComposerModels(() => props.selected);
  const macro = () =>
    props.agents.find((agent) => agent.id === MACRO_PERSONA_ID);
  const macroCatalog = createComposerModels(macro);
  const models = createMemo(() =>
    enrichCatalogOptionsWithProviders(
      selectedCatalog.models().map((option) => ({
        id: option.id,
        label: modelLabel(option.id, option.name, option.description),
        description: option.description ?? undefined,
        group: option.group ?? undefined,
      })),
      configuredProviders()
    )
  );
  const suggestedModels = createMemo(() =>
    enrichCatalogOptionsWithProviders(
      (macro() ? macroCatalog.models() : selectedCatalog.models()).map(
        (option) => ({
          id: option.id,
          label: modelLabel(option.id, option.name, option.description),
          description: option.description ?? undefined,
          group: option.group ?? undefined,
        })
      ),
      configuredProviders()
    )
  );

  return (
    <UnifiedModelSelector
      state={{
        agent: props.selected,
        showModelLabel: true,
        agents: props.agents.filter((agent) => agent.id !== MACRO_PERSONA_ID),
        model:
          props.modelOverride ??
          props.selected?.defaultModel ??
          selectedCatalog.currentModel(),
        models: models(),
        suggestedModels: suggestedModels(),
        suggestedSelected: props.selected?.id === MACRO_PERSONA_ID,
        suggestedDisabled: Boolean(
          (macro() ?? props.selected)?.unavailableReason
        ),
        loading: props.loading,
        onModel: (model) => {
          if (!props.selected) return false;
          props.onSelect(props.selected, model);
          return true;
        },
        onSuggestedModel: (model) => {
          const agent = macro() ?? props.selected;
          if (!agent || agent.unavailableReason) return false;
          props.onSelect(agent, model);
          return true;
        },
        onAgent: (agent) => props.onSelect(agent),
        onConnect: props.onConnect,
        onCreate: props.onCreate,
        onEffort: () => {},
        onSpeed: () => {},
      }}
    />
  );
}
