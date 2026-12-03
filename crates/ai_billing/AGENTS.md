# ai_billing

Always-allow AI admission port and shared error types.

## Scope

- Owns: `AiAdmissionService`, `DisabledAiAdmissionService`, `AiAdmissionError`, `DenyReason`, `PlanTier`, and `inbound::admission` HTTP response types shared by downstream AI crates.
- Does not own: Stripe, subscriptions, prepaid credits, overage billing, pricing environment configuration, or usage recording (observational usage logging lives in `crates/ai_usage`).

## Map

- `src/domain/admission.rs` — `AiAdmissionService` trait and always-allow `DisabledAiAdmissionService`.
- `src/domain/models.rs` — `PlanTier` and `DenyReason` API vocabulary.
- `src/inbound/admission.rs` — `AiAdmissionErrorBody` and `IntoResponse` mapping.

## Checks

- `cargo test -p ai_billing`
