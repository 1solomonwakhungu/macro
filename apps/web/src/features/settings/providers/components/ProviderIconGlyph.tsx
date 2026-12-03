import OpenAiIcon from '@core/component/AI/assets/openai.svg';
import GlobeIcon from '@icon/system/regular/globe.svg';
import PlugIcon from '@icon/system/regular/plug.svg';
import TerminalIcon from '@icon/system/regular/terminal.svg';
import TerminalWindowIcon from '@icon/system/regular/terminal-window.svg';
import ClaudeIcon from '@icon/wide-claude.svg';
import CursorIcon from '@icon/wide-cursor-ide.svg';
import GoogleIcon from '@phosphor-fill/google-logo-fill.svg';
import { Match, Switch } from 'solid-js';
import { HarnessIcon } from '../../integration-ui';

/** Brand or system icon representing a built-in harness or custom provider. */
export function ProviderIconGlyph(props: { kind: string }) {
  return (
    <HarnessIcon>
      <Switch fallback={<GlobeIcon />}>
        <Match when={props.kind === 'claude-code'}>
          <ClaudeIcon />
        </Match>
        <Match when={props.kind === 'antigravity'}>
          <GoogleIcon />
        </Match>
        <Match when={props.kind === 'codex'}>
          <OpenAiIcon />
        </Match>
        <Match when={props.kind === 'cursor'}>
          <CursorIcon />
        </Match>
        <Match
          when={
            props.kind === 'opencode' ||
            props.kind === 'hermes' ||
            props.kind === 'pi'
          }
        >
          <TerminalWindowIcon />
        </Match>
        <Match when={props.kind === 'acp-registry'}>
          <PlugIcon />
        </Match>
        <Match when={props.kind === 'custom-acp'}>
          <TerminalIcon />
        </Match>
      </Switch>
    </HarnessIcon>
  );
}
