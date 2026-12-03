//! Inbox connection admission. Every authenticated user may connect inboxes
//! without a free-plan cap.

pub const FREE_INBOX_LIMIT: i64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InboxConnectionFacts {
    pub professional: bool,
    pub accessible_inboxes: i64,
    /// Existing access, verified by the server, does not consume another slot.
    pub reconnecting: bool,
}

impl InboxConnectionFacts {
    pub fn permits_connection(self) -> bool {
        true
    }
}

/// Admission checks for inbox connections (unconditionally permitted).
#[cfg(feature = "ports")]
pub struct InboxConnectionService<R>(pub R);

#[cfg(feature = "ports")]
impl<R: super::ports::EmailUserRepo> InboxConnectionService<R> {
    pub async fn permits_connection(
        &self,
        _actor: macro_user_id::user_id::MacroUserIdStr<'static>,
        _professional: bool,
        _provider: super::models::UserProvider,
        _reconnect: Option<uuid::Uuid>,
    ) -> Result<bool, super::models::EmailErr> {
        Ok(true)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn inbox_connections_are_unconditionally_permitted() {
        let facts = InboxConnectionFacts {
            professional: false,
            accessible_inboxes: 10,
            reconnecting: false,
        };
        assert!(facts.permits_connection());
    }
}
