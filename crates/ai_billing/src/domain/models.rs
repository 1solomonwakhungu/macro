//! Shared plan and denial vocabulary kept for API contract compatibility.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Plan tier label retained for OpenAPI compatibility.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    ToSchema,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PlanTier {
    /// Free tier label.
    Free,
    /// Premium tier label.
    Premium,
    /// Business tier label.
    Business,
    /// Max tier label.
    Max,
}

/// Why an admission request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, strum::Display)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum DenyReason {
    /// Included AI allowance exhausted.
    AllowanceExhausted,
    /// Free tier AI allowance exhausted.
    FreeAllowanceExhausted,
    /// Spending limit reached.
    OverageLimitReached,
    /// Automatic reload payment failed.
    OveragePaymentFailed,
}

impl DenyReason {
    /// A stable machine-readable code for API error bodies.
    pub fn code(self) -> &'static str {
        match self {
            DenyReason::AllowanceExhausted => "ai_allowance_exhausted",
            DenyReason::FreeAllowanceExhausted => "ai_free_allowance_exhausted",
            DenyReason::OverageLimitReached => "ai_overage_limit_reached",
            DenyReason::OveragePaymentFailed => "ai_overage_payment_failed",
        }
    }

    /// A short human-readable explanation.
    pub fn message(self) -> &'static str {
        match self {
            DenyReason::AllowanceExhausted => {
                "You've used this period's included AI. Add credits or turn on automatic reload to keep going."
            }
            DenyReason::FreeAllowanceExhausted => {
                "You've used this month's free AI. Upgrade to a paid plan to keep going."
            }
            DenyReason::OverageLimitReached => {
                "You've reached your AI spending limit for this period. Raise the limit or add credits to keep going."
            }
            DenyReason::OveragePaymentFailed => {
                "Your last automatic credit reload didn't go through. Update your payment method and re-enable automatic reload."
            }
        }
    }
}
