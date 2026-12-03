use crate::domain::models::model_access::PAID_DEFAULT_MODEL;
use crate::domain::ports::ModelAccessService;

/// Default [`ModelAccessService`]: every user has access to every model.
#[derive(Debug, Default, Clone, Copy)]
pub struct ModelAccessServiceImpl;

impl ModelAccessService for ModelAccessServiceImpl {
    fn best_model(&self, _professional: bool) -> &'static str {
        PAID_DEFAULT_MODEL
    }

    fn has_access(&self, _professional: bool, _model_id: &str) -> bool {
        true
    }
}

#[cfg(test)]
mod test;
