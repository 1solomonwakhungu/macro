# Docs

| Directory | Contents |
| --- | --- |
| [`development/`](development/) | How to build, run, test, and style code in this repository. |
| [`guides/`](guides/) | End-to-end walkthroughs: adding a service, entity, block, and more. |
| [`architecture/`](architecture/) | How shipped systems work today. |
| [`design/`](design/) | Proposals, plans, and audits; check each doc's status. |
| [`runbooks/`](runbooks/) | Rollouts, migrations, imports, demos, and the response steps that prod alerts link to. |
| [`agent-guide/`](agent-guide/) | How browser agents operate the app, not how to develop it. |

Docs that belong to one app, service, or crate live next to its code.

External chats: [architecture](architecture/external-chats.md), its WhatsApp
provider ([linked devices](architecture/whatsapp-linked-devices.md)) and the
[External view walkthrough](agent-guide/external.md).

Document sync: [DSS sync router](architecture/sync-router.md).

Email: [frontend architecture](architecture/email.md) and
[backend composition and boundaries](architecture/email-backend.md).

[Firecracker security model](architecture/firecracker-computers-security.md), the
[Firecracker rollout](runbooks/firecracker-computers-rollout.md), and the

Contacts: [disk-backed directory implementation plan](design/disk-backed-contacts.md),
[approved name-focused search design](design/contact-name-search-proposal.md) (implementation in progress).

Local cache fill: [streamed cache sync](architecture/streamed-cache-sync.md).

Agent guidance per SDK area: [`@routing` and `@agent`](architecture/agent-sdk-guidance.md).

MCP servers: [public MCP and the ChatGPT server](architecture/mcp-surfaces.md).

Observability: [Grafana for Datadog users](guides/grafana-for-datadog-users.md)
(service pages, traces, logs and queries in Grafana).

Bots: [building a bot](guides/bots.md) (set one up in the app, then search and
post from the TypeScript SDK).

Agent session activity: [correlation and visibility](architecture/agent-activity-correlation.md).

Agent screens: [watch and take over an agent teammate's desktop](design/agent-screen.md).

CAPTCHA vision lab: [Kimi vision smoke test on loopback challenge families](design/kimi-vision-captcha-lab.md) (lab only).

CRM: [selective email contribution design](design/crm-selective-email-contribution.md).

## Unbilled BYO-provider setup

Macro runs without paywalls, Stripe billing, or mandatory server AI keys. Users configure AI providers and local harnesses in **Settings → Providers** (`/app/settings/providers`, backed by [`crates/provider_configs`](../crates/provider_configs/AGENTS.md)) or via `macrod` ([`crates/coding_agent_worker`](../crates/coding_agent_worker/AGENTS.md)):

- **Built-in local CLI/ACP harnesses & Cursor:** Claude Code, Antigravity CLI (`agy acp`), Codex, OpenCode, Hermes, Pi, and Cursor (Cursor connects directly with its own Cursor API key).
- **ACP Registry:** browse and install agents with `macrod registry list`, `macrod registry install <agent-id>`, or one-click install in **Settings → Providers** (desktop).
- **Custom Provider URL + API Key instances:** default to **Claude Code**, switchable across the 6 custom-endpoint built-in CLI harnesses (**Claude Code**, **Antigravity CLI**, **Codex**, **OpenCode**, **Hermes**, **Pi**), an **ACP Registry** agent, or a **custom ACP command** (while **Cursor** uses its own direct API-key configuration), and power both coding-agent sessions (`GET /runtime/providers`) and built-in Workspace AI (`@Macro` chat, inline AI, database AI, agent sessions) via `<slug>/<model-id>`.
- **Local environment variables:** set `PROVIDER_CONFIG_ENCRYPTION_KEY` (shared between `authentication_service` and `agent_harness_service`) for local AES-256-GCM secret encryption without AWS KMS, and `PROVIDER_CONFIG_ALLOW_PRIVATE_HOSTS=true` to reach loopback/LAN endpoints (e.g. Ollama). See [Running locally](development/running-locally.md#integration-secrets).
