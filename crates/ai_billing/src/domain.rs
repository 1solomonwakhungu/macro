//! Domain types and unconditional admission port.

pub mod admission;
pub mod models;

pub use admission::{
    AdmissionFuture, AiAdmissionError, AiAdmissionService, DisabledAiAdmissionService,
};
pub use models::{DenyReason, PlanTier};
