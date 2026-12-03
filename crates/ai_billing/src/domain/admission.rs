//! Shared admission port for user-owned AI work.

use super::DenyReason;
use ai_usage::AiFeature;
use macro_user_id::user_id::MacroUserIdStr;
use std::{future::Future, pin::Pin};

/// Public admission failure.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, thiserror::Error,
)]
#[serde(rename_all = "snake_case")]
pub enum AiAdmissionError {
    /// The allowance policy refused new work.
    #[error("{}", .0.message())]
    Denied(DenyReason),
    /// Validation is temporarily unavailable.
    #[error("AI usage validation is temporarily unavailable. Please try again.")]
    Unavailable,
}

impl AiAdmissionError {
    /// Stable public failure code, also suitable for tools and queued commands.
    pub fn code(self) -> &'static str {
        match self {
            Self::Denied(reason) => reason.code(),
            Self::Unavailable => "ai_billing_unavailable",
        }
    }

    /// Whether a bounded retry may succeed.
    pub fn is_retryable(self) -> bool {
        matches!(self, Self::Unavailable)
    }
}

/// Object-safe future returned by the shared admission port.
pub type AdmissionFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(), AiAdmissionError>> + Send + 'a>>;

/// Admission port for user-owned AI work.
pub trait AiAdmissionService: Send + Sync + 'static {
    /// Validate new AI work.
    fn admit<'a>(&'a self, user: &'a MacroUserIdStr<'_>, feature: AiFeature)
    -> AdmissionFuture<'a>;
}

/// Always-allow admission implementation used by all hosts.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisabledAiAdmissionService;

impl AiAdmissionService for DisabledAiAdmissionService {
    fn admit<'a>(
        &'a self,
        _user: &'a MacroUserIdStr<'_>,
        _feature: AiFeature,
    ) -> AdmissionFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[tokio::test]
    async fn disabled_admission_always_allows() {
        let user = MacroUserIdStr::try_from("macro|user@example.com").unwrap();
        let result = DisabledAiAdmissionService
            .admit(&user, AiFeature::Chat)
            .await;
        assert_eq!(result, Ok(()));
    }
}
