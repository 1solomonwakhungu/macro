import { LOCAL_ONLY } from '@core/constant/featureFlags';
import { fireAndForget } from '@core/util/fireAndForget';
import { createEffect, Match, onCleanup, Show, Switch } from 'solid-js';
import { BypassButton } from '../components/bypass-button';
import {
  animateStepChange,
  focusStepHeading,
} from '../components/motion/step-change';
import { OnboardingShell } from '../components/onboarding-shell';
import { StepFallback } from '../components/step-fallback';
import { OnboardingTrustDetails } from '../components/trust-details';
import { useOnboardingContext } from '../context/onboarding-context';
import { canBypassOnboarding } from '../core/staff';
import {
  isStoryStep,
  type OnboardingStep,
  previousOnboardingStep,
  type StepOutcome,
} from '../core/steps';
import { joinedTeamName, type Welcome } from '../core/team';
import { createFlowFinish } from '../primitives/flow-finish';
import { createOnboardingFlow } from '../primitives/onboarding-flow';
import { EmailStep } from './email-step';
import { RoutinesStep } from './routines-step';
import { StoryStageView } from './story-stage-view';
import { TeamStep } from './team-step';
import { ToolsStep } from './tools-step';

/** The signed-in onboarding steps, from the workspace slides into the workspace. */
export function OnboardingFlowView(props: {
  /** A deep link to land on after onboarding. */
  next: string | undefined;
  /** Raw `?step` from the entry link. Unknown values are ignored. */
  step?: string;
  onNavigate: (target: string) => void;
  /**
   * Called instead of `onNavigate` once onboarding completes, with where the
   * app would go; the host shows something first. Defaults to `onNavigate`.
   */
  onFinished?: (target: string) => void;
  onSignedOut: () => void;
}) {
  const context = useOnboardingContext();
  const emailAccounts = context.createEmailAccounts();
  // Read once for the completion rollup; only the tools step polls.
  const connectedTools = context.createConnectedTools({ poll: false });
  const record = context.createOnboardingRecord();
  const teamDirectory = context.createTeamDirectory({
    domain: () => undefined,
    ownEmail: () => undefined,
  });
  // The work step offers Outlook beside Google; Read more then covers both.
  const outlookAvailable = context.createOutlookAvailability();

  const finish = createFlowFinish(context, {
    next: () => props.next,
    onNavigate: (target) => (props.onFinished ?? props.onNavigate)(target),
    completionRollup: () => {
      const accounts = emailAccounts.accounts();
      return {
        emails_connected: accounts.t === 'ready' ? accounts.value.length : 0,
        connectors_connected: [...connectedTools.connected()],
      };
    },
  });
  const flow = createOnboardingFlow(context, {
    requestedStep: () => props.step,
    record,
    signupMethod: () => {
      const accounts = emailAccounts.accounts();
      if (accounts.t !== 'ready') return undefined;
      return accounts.value.length > 0 ? 'google' : 'email_code';
    },
    finishing: finish.finishing,
  });

  // The person's first generation starts as soon as an inbox is connected,
  // whether or not the flow ends with the routines step; the server runs it
  // once per person, so once here is enough.
  let generationStarted = false;
  createEffect(() => {
    if (generationStarted || !context.suggestionGenerationEnabled()) return;
    const accounts = emailAccounts.accounts();
    if (accounts.t !== 'ready' || accounts.value.length === 0) return;
    generationStarted = true;
    context.startSuggestionGeneration();
  });

  // Leaving is the host's decision; the flow only reports why.
  createEffect(() => {
    const status = flow.status();
    if (status.t === 'signed-out') props.onSignedOut();
    else if (status.t === 'complete') props.onNavigate(finish.afterTarget());
  });

  let content!: HTMLDivElement;
  let stopMotion: (() => void) | undefined;
  onCleanup(() => stopMotion?.());

  const step = () => {
    const status = flow.status();
    return status.t === 'active' ? status.step : undefined;
  };
  const storyStep = () => {
    const current = step();
    return current && isStoryStep(current) ? current : undefined;
  };

  const goTo = (next: OnboardingStep | undefined) => {
    const current = step();
    if (!next || !current || next === current) return;
    stopMotion?.();
    stopMotion = animateStepChange(content, current, next, () => {
      flow.commit(next);
      queueMicrotask(() => focusStepHeading(content));
    });
  };
  // Someone who already joined a team (invite link or domain) has nothing to
  // do on the team step, so the flow passes over it in both directions.
  const passesTeam = (target: OnboardingStep | undefined) => {
    const teams = teamDirectory.teams();
    return target === 'team' && teams.t === 'ready' && teams.value.length > 0;
  };
  // Someone who already joined a team is welcomed to it instead of being asked
  // to create a workspace. The welcome waits for the team list so it never
  // flashes the creation copy first. When the list can't be read (offline, or
  // the read failed) it welcomes them to Macro, promising neither, rather
  // than holding up setup.
  const welcome = (): Welcome => {
    const teams = teamDirectory.teams();
    if (teams.t === 'error') return { t: 'unknown' };
    const viewer = context.viewer();
    if (teams.t !== 'ready' || viewer.t !== 'signed-in')
      return { t: 'workspace' };
    const name = joinedTeamName(teams.value, viewer.viewer.id);
    return name ? { t: 'team', name } : { t: 'workspace' };
  };
  const welcomeAwaitsTeams = () =>
    storyStep() === 'welcome' && teamDirectory.teams().t === 'loading';
  const finishOrRoutines = () => {
    if (finish.finishing()) return;
    if (!context.routineSuggestionsEnabled()) {
      fireAndForget(finish.finish(), 'onboarding');
      return;
    }
    goTo('routines');
  };
  const advance = (outcome: StepOutcome = 'completed') => {
    if (finish.finishing()) return;
    const current = step();
    const next = flow.leave(outcome);
    const skipsTeam = passesTeam(next);
    if (skipsTeam)
      context.track('onboarding_v4_team', { action: 'already_on_team' });
    if (current === 'team' || skipsTeam) {
      finishOrRoutines();
      return;
    }
    goTo(next);
  };
  const viewerEmail = () => {
    const viewer = context.viewer();
    return viewer.t === 'signed-in' ? viewer.viewer.email : undefined;
  };
  const back = () => {
    const current = step();
    if (current === 'routines') return undefined;
    const previous = current && previousOnboardingStep(current);
    const target = passesTeam(previous) ? 'tools' : previous;
    return target && !finish.finishing() ? () => goTo(target) : undefined;
  };

  return (
    <OnboardingShell
      wide
      onBack={back()}
      overlay={
        <Show
          when={(LOCAL_ONLY || canBypassOnboarding(viewerEmail())) && step()}
        >
          {(current) => (
            <BypassButton
              disabled={finish.finishing()}
              onBypass={() =>
                fireAndForget(finish.bypass(current()), 'onboarding')
              }
            />
          )}
        </Show>
      }
      explainer={
        step() === 'security' || step() === 'work' || step() === 'personal' ? (
          <OnboardingTrustDetails
            topic={step() === 'security' ? 'security' : 'google'}
            microsoft={step() === 'work' && outlookAvailable()}
          />
        ) : undefined
      }
    >
      <div ref={content} class="flex flex-col gap-8">
        <Switch fallback={<StepFallback />}>
          <Match when={welcomeAwaitsTeams()}>
            <StepFallback />
          </Match>
          <Match when={storyStep()}>
            {(story) => (
              <StoryStageView
                step={story()}
                welcome={welcome()}
                onNext={() => advance()}
                onWorkspaceContinue={(color) => {
                  const viewer = context.viewer();
                  if (viewer.t !== 'signed-in') return;
                  context.applyAccent(color, viewer.viewer.id);
                  advance();
                }}
              >
                <ToolsStep onContinue={() => advance()} />
              </StoryStageView>
            )}
          </Match>
          <Match when={step() === 'work' || step() === 'personal'}>
            <EmailStep
              mode={step() === 'personal' ? 'personal' : 'work'}
              signupProvider={
                step() === 'work' ? flow.signupProvider() : undefined
              }
              onContinue={() => advance()}
              onSkip={() => advance('skipped')}
            />
          </Match>
          <Match when={step() === 'team'}>
            <TeamStep
              finishing={finish.finishing()}
              onContinue={() => advance()}
              onSkip={() => advance('skipped')}
            />
          </Match>
          <Match when={step() === 'routines'}>
            <RoutinesStep
              finishing={finish.finishing()}
              onFinish={() => fireAndForget(finish.finish(), 'onboarding')}
            />
          </Match>
        </Switch>
      </div>
    </OnboardingShell>
  );
}
