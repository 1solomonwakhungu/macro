//! Memory host composition using the shared, configured tool services.

use ai_tools::{ToolServiceContext, build_tool_service_context_from_env};
use tokio_util::task::TaskTracker;

use memory::config::Config;

/// Build memory's tools at startup.
#[tracing::instrument(skip_all, err)]
pub async fn build_tool_service_context(
    pool: sqlx::PgPool,
    _config: &Config,
    event_task_tracker: TaskTracker,
    import_jobs: ai_tools::ImportJobs,
) -> anyhow::Result<ToolServiceContext> {
    let recorder = ai_usage::pg_recorder(pool.clone());
    build_tool_service_context_from_env(
        pool,
        event_task_tracker,
        import_jobs,
        recorder,
        // No authentication service here: there are no connectors (they need
        // one), and the email tools cannot look up send-as aliases.
        None,
        email::domain::senders::UnavailableEmailSenderProvider,
    )
    .await
}
