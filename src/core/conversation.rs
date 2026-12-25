//! Conversation keys are internal storage identifiers, never delivery addresses.
fn scoped(platform: &str, guild: &str, channel: &str) -> String {
    format!("{platform}:{}:{guild}:{channel}", guild.len())
}

pub fn discord(guild: &str, channel: &str) -> String {
    scoped("discord", guild, channel)
}

/// Missing identifiers deliberately select a stateless translation.
pub fn api(guild: &str, channel: Option<&str>) -> String {
    match channel {
        Some(id) if !guild.trim().is_empty() && !id.trim().is_empty() => scoped("api", guild, id),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_channel_in_different_contexts_never_shares_a_key() {
        let key = api("1", Some("2"));
        assert_ne!(key, api("3", Some("2")));
        assert_ne!(key, discord("1", "2"));
        assert_ne!(discord("1", "2"), discord("3", "2"));
        assert_ne!(key, crate::core::telegram::telegram_context_id(2));
        assert_ne!(api("a:b", Some("c")), api("a", Some("b:c")));
        assert!(api("1", None).is_empty());
        assert!(api("1", Some(" ")).is_empty());
    }
}
