#![deny(missing_docs)]

//! Unconditional AI admission port and shared types.
//!
//! Billing, plan caps, prepaid credits, and Stripe collection have been
//! removed: [`DisabledAiAdmissionService`] admits every AI call without
//! consulting external billing state or environment pricing variables.
//! Observational usage logging continues directly in `ai_usage`.

pub mod domain;
pub mod inbound;

pub use ai_usage::{AiFeature, AiUsageEnforcement};
pub use domain::{
    AdmissionFuture, AiAdmissionError, AiAdmissionService, DenyReason, DisabledAiAdmissionService,
    PlanTier,
};
