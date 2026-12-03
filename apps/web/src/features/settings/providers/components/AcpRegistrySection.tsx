import { isDesktopPlatform } from '@core/util/platform';
import CaretDownIcon from '@icon/system/regular/caret-down.svg';
import CaretRightIcon from '@icon/system/regular/caret-right.svg';
import DownloadSimpleIcon from '@icon/system/regular/download-simple.svg';
import MagnifyingGlassIcon from '@icon/system/regular/magnifying-glass.svg';
import PlusIcon from '@icon/system/regular/plus.svg';
import { Badge, Button, Input, Spinner } from '@ui';
import { createMemo, createSignal, For, Show } from 'solid-js';
import { MachineSection } from '../../components/connected-runtimes-section';
import { SettingsCard } from '../../primitives';
import {
  filterAcpRegistryAgents,
  type MergedAcpRegistryAgent,
} from '../core/provider-form';
import { ProviderIconGlyph } from './ProviderIconGlyph';

export function AcpRegistrySection(props: {
  agents: readonly MergedAcpRegistryAgent[];
  loading: boolean;
  installingAgentId?: string;
  onInstall?: (agent: MergedAcpRegistryAgent) => void;
  onAddProvider: (agent: MergedAcpRegistryAgent) => void;
}) {
  const [expanded, setExpanded] = createSignal(false);
  const [query, setQuery] = createSignal('');

  const filtered = createMemo(() =>
    filterAcpRegistryAgents(props.agents, query())
  );
  const displayed = createMemo(() =>
    expanded() || query().trim().length > 0
      ? filtered()
      : filtered().slice(0, 6)
  );
  const hasMore = () =>
    !expanded() && query().trim().length === 0 && filtered().length > 6;

  return (
    <div data-settings-target="acp-registry">
      <div class="mb-3 flex flex-wrap items-center justify-between gap-2 px-6">
        <div class="flex items-center gap-2">
          <h2 class="text-sm font-semibold text-ink">ACP Registry</h2>
          <Show when={props.agents.length > 0}>
            <span class="text-xs text-ink-extra-muted">
              {props.agents.length} agents
            </span>
          </Show>
        </div>
        <Show when={props.agents.length > 6}>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onClick={() => setExpanded((current) => !current)}
          >
            <Show
              when={expanded()}
              fallback={<CaretRightIcon class="size-3.5 shrink-0" />}
            >
              <CaretDownIcon class="size-3.5 shrink-0" />
            </Show>
            {expanded() ? 'Show fewer' : 'Browse all'}
          </Button>
        </Show>
      </div>

      <SettingsCard inset="wide">
        <div class="px-6 py-3">
          <div class="flex items-center gap-2">
            <div class="relative flex-1">
              <MagnifyingGlassIcon
                aria-hidden="true"
                class="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-ink-extra-muted"
              />
              <Input
                size="sm"
                class="w-full pl-9"
                aria-label="Search ACP Registry"
                placeholder="Search ACP Registry agents (name, id, npx, binary…)"
                value={query()}
                onInput={(event) => setQuery(event.currentTarget.value)}
              />
            </div>
          </div>
        </div>

        <Show
          when={!props.loading || props.agents.length > 0}
          fallback={
            <p class="px-6 py-4 text-xs text-ink-muted">
              Loading ACP Registry catalog…
            </p>
          }
        >
          <Show
            when={displayed().length > 0}
            fallback={
              <p class="px-6 py-4 text-xs text-ink-muted">
                {props.agents.length === 0
                  ? 'No ACP Registry agents available right now.'
                  : 'No ACP Registry agents match that search.'}
              </p>
            }
          >
            <For each={displayed()}>
              {(agent) => {
                const installing = () => props.installingAgentId === agent.id;
                return (
                  <MachineSection aria-label={agent.name}>
                    <ProviderIconGlyph kind="acp-registry" />
                    <div class="min-w-0 flex-1">
                      <div class="flex flex-wrap items-start justify-between gap-3">
                        <div class="flex min-w-0 flex-wrap items-center gap-2">
                          <h3 class="min-w-0 text-sm/5 font-medium text-ink">
                            {agent.name}
                          </h3>
                          <span class="rounded-md bg-ink/5 px-1.5 py-0.5 font-mono text-[11px] text-ink-muted">
                            v{agent.version}
                          </span>
                          <For each={agent.distributions}>
                            {(dist) => (
                              <Badge variant="outline" size="xs">
                                {dist}
                              </Badge>
                            )}
                          </For>
                          <Show when={isDesktopPlatform() && agent.installed}>
                            <Badge variant="success" size="xs">
                              Installed
                            </Badge>
                          </Show>
                        </div>

                        <div class="flex shrink-0 flex-wrap items-center gap-2">
                          <Show
                            when={
                              isDesktopPlatform() &&
                              props.onInstall &&
                              !agent.installed
                            }
                          >
                            <Button
                              type="button"
                              variant="secondary"
                              size="xs"
                              disabled={Boolean(props.installingAgentId)}
                              onClick={() => props.onInstall?.(agent)}
                            >
                              <Show
                                when={installing()}
                                fallback={
                                  <DownloadSimpleIcon class="size-3.5 shrink-0 pointer-events-none" />
                                }
                              >
                                <Spinner
                                  size="sm"
                                  decorative
                                  class="size-3.5"
                                />
                              </Show>
                              {installing() ? 'Installing…' : 'Install'}
                            </Button>
                          </Show>
                          <Button
                            type="button"
                            variant="secondary"
                            size="xs"
                            onClick={() => props.onAddProvider(agent)}
                          >
                            <PlusIcon class="size-3 shrink-0 pointer-events-none" />
                            Add Provider
                          </Button>
                        </div>
                      </div>

                      <Show when={agent.description}>
                        <p class="mt-1 text-sm text-ink-muted">
                          {agent.description}
                        </p>
                      </Show>
                      <p class="mt-1 font-mono text-[11px] text-ink-extra-muted">
                        {agent.id}
                      </p>
                    </div>
                  </MachineSection>
                );
              }}
            </For>

            <Show when={hasMore()}>
              <div class="px-6 py-3">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => setExpanded(true)}
                >
                  Show all {filtered().length} agents
                </Button>
              </div>
            </Show>
          </Show>
        </Show>
      </SettingsCard>
    </div>
  );
}
