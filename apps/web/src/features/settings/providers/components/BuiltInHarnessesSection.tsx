import { isDesktopPlatform } from '@core/util/platform';
import ArrowsClockwiseIcon from '@icon/system/regular/arrows-clockwise.svg';
import PlusIcon from '@icon/system/regular/plus.svg';
import type {
  MacrodDetectedAgentsResponse,
  MacrodPresetDiagnostic,
} from '@macro/tauri/macrod';
import type { BuiltInHarnessDescriptor } from '@service-auth/providers-types';
import { Badge, Button } from '@ui';
import { For, type JSX, Show } from 'solid-js';
import { MachineSection } from '../../components/connected-runtimes-section';
import { SettingsCard } from '../../primitives';
import { ProviderIconGlyph } from './ProviderIconGlyph';

function findDiagnostic(
  detected: MacrodDetectedAgentsResponse | undefined,
  harnessId: string
): MacrodPresetDiagnostic | undefined {
  return detected?.all_presets?.find((preset) => preset.id === harnessId);
}

function isAgentDetected(
  detected: MacrodDetectedAgentsResponse | undefined,
  harnessId: string
): boolean | undefined {
  if (!detected) return undefined;
  const diagnostic = findDiagnostic(detected, harnessId);
  if (diagnostic) return diagnostic.installed;
  return detected.agents.some((agent) => agent.id === harnessId);
}

export function BuiltInHarnessesSection(props: {
  harnesses: readonly BuiltInHarnessDescriptor[];
  detected?: MacrodDetectedAgentsResponse;
  detecting: boolean;
  detectError?: string;
  onRefreshDetection: () => void;
  onAddCustomInstance: (harness: BuiltInHarnessDescriptor) => void;
  /** Rendered inline for Cursor's existing API-key & default-model flow. */
  cursorSection: JSX.Element;
  /** Rendered inline for Codex Cloud OAuth when enabled. */
  codexSection?: JSX.Element;
}) {
  const cliHarnesses = () =>
    props.harnesses.filter((harness) => harness.id !== 'cursor');

  return (
    <div data-settings-target="built-in-providers">
      <div class="mb-3 flex flex-wrap items-center justify-between gap-2 px-6">
        <h2 class="text-sm font-semibold text-ink">
          Built-in providers &amp; local CLI harnesses
        </h2>
        <Show when={isDesktopPlatform()}>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={props.detecting}
            onClick={props.onRefreshDetection}
          >
            <ArrowsClockwiseIcon
              class={`size-3.5 shrink-0 ${props.detecting ? 'animate-spin' : ''}`}
            />
            {props.detecting ? 'Checking…' : 'Refresh'}
          </Button>
        </Show>
      </div>

      <SettingsCard inset="wide">
        <Show when={isDesktopPlatform() && props.detectError}>
          <p class="px-6 py-3 text-xs text-ink-muted">{props.detectError}</p>
        </Show>

        <For each={cliHarnesses()}>
          {(harness) => {
            const diagnostic = () => findDiagnostic(props.detected, harness.id);
            const installed = () => isAgentDetected(props.detected, harness.id);
            return (
              <MachineSection aria-label={harness.displayName}>
                <ProviderIconGlyph kind={harness.id} />
                <div class="min-w-0 flex-1">
                  <div class="flex flex-wrap items-start justify-between gap-3">
                    <div class="flex min-w-0 flex-wrap items-center gap-2">
                      <h3 class="min-w-0 text-sm/5 font-medium text-ink">
                        {harness.displayName}
                      </h3>
                      <span class="rounded-md bg-ink/5 px-1.5 py-0.5 font-mono text-[11px] text-ink-muted">
                        {harness.cliBinary}
                      </span>
                      <Show when={isDesktopPlatform() && installed() === true}>
                        <Badge
                          variant={
                            diagnostic()?.needs_install
                              ? 'secondary'
                              : 'success'
                          }
                          size="xs"
                        >
                          {diagnostic()?.needs_install
                            ? 'Adapter install needed'
                            : 'Installed'}
                        </Badge>
                      </Show>
                      <Show when={isDesktopPlatform() && installed() === false}>
                        <Badge variant="outline" size="xs">
                          Not installed
                        </Badge>
                      </Show>
                    </div>
                    <Show when={harness.supportsCustomEndpoint}>
                      <Button
                        type="button"
                        variant="secondary"
                        size="xs"
                        class="shrink-0"
                        onClick={() => props.onAddCustomInstance(harness)}
                      >
                        <PlusIcon class="size-3 shrink-0 pointer-events-none" />
                        Add custom instance
                      </Button>
                    </Show>
                  </div>

                  <p class="mt-1 text-sm text-ink-muted">
                    {harness.description}
                  </p>

                  <p class="mt-1.5 text-xs text-ink-extra-muted">
                    <Show
                      when={diagnostic()?.binary_path}
                      fallback={
                        <Show
                          when={
                            diagnostic() &&
                            !diagnostic()!.installed &&
                            diagnostic()!.missing.length > 0
                          }
                          fallback={harness.authHint}
                        >
                          {`Missing on PATH: ${diagnostic()!.missing.join(', ')}. ${harness.authHint}`}
                        </Show>
                      }
                    >
                      {(binaryPath) => (
                        <>
                          <span class="font-mono">{binaryPath()}</span>
                          {diagnostic()?.note
                            ? ` · ${diagnostic()!.note}`
                            : ` · ${harness.authHint}`}
                        </>
                      )}
                    </Show>
                  </p>
                </div>
              </MachineSection>
            );
          }}
        </For>

        {props.cursorSection}
        {props.codexSection}
      </SettingsCard>
    </div>
  );
}
