import type { AgentSession } from '@core/agent-session/AgentSession';

/** Deliver a foreground session action. */
export async function issueSessionAction(
  session: Pick<AgentSession, 'issue'>,
  ...args: Parameters<AgentSession['issue']>
) {
  return await session.issue(...args);
}
