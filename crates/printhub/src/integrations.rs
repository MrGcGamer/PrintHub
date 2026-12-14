//! Settings of the Home Assistant link and the failure detector, kept in the database so an
//! admin can change them without a restart.

use std::time::Duration;

use crate::store::Db;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Empty: no Home Assistant link.
    pub mqtt_host: String,
    pub mqtt_port: u16,
    pub mqtt_username: String,
    pub mqtt_password: String,
    /// Empty: the model is reached directly, without an SSH tunnel.
    pub ssh_host: String,
    pub ssh_port: u16,
    pub ssh_user: String,
    /// The model server as seen from the SSH server.
    pub model_host: String,
    pub model_port: u16,
    pub model_api_key: String,
    pub model_name: String,
    pub detect_enabled: bool,
    pub interval: Duration,
    pub recheck: Duration,
    pub confirm_count: u32,
    pub auto_pause: bool,
    /// Reasoning tokens the model may spend per check; 0 leaves it unlimited.
    pub thinking_budget: u32,
}

impl Settings {
    /// Whether the detector has what it needs to ask the model.
    pub fn detector_ready(&self) -> bool {
        self.detect_enabled && !self.model_host.is_empty() && !self.model_name.is_empty()
    }
}

/// A host name or address that is safe on an `ssh` command line: never an option, no spaces.
pub fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
}

/// As `valid_host`, for the SSH user name.
pub fn valid_user(user: &str) -> bool {
    valid_host(user) && !user.contains(':')
}

pub async fn load(db: &Db) -> Result<Settings, sqlx::Error> {
    let r = sqlx::query!(
        r#"SELECT mqtt_host, mqtt_port, mqtt_username, mqtt_password, ssh_host, ssh_port,
                  ssh_user, model_host, model_port, model_api_key, model_name,
                  detect_enabled AS "detect_enabled: bool", interval_secs, recheck_secs,
                  confirm_count, auto_pause AS "auto_pause: bool", thinking_budget
           FROM integration_settings WHERE id = 1"#
    )
    .fetch_one(db)
    .await?;
    let port = |p: i64| u16::try_from(p).unwrap_or_default();
    let secs = |s: i64| Duration::from_secs(u64::try_from(s).unwrap_or(1).max(1));
    Ok(Settings {
        mqtt_host: r.mqtt_host,
        mqtt_port: port(r.mqtt_port),
        mqtt_username: r.mqtt_username,
        mqtt_password: r.mqtt_password,
        ssh_host: r.ssh_host,
        ssh_port: port(r.ssh_port),
        ssh_user: r.ssh_user,
        model_host: r.model_host,
        model_port: port(r.model_port),
        model_api_key: r.model_api_key,
        model_name: r.model_name,
        detect_enabled: r.detect_enabled,
        interval: secs(r.interval_secs),
        recheck: secs(r.recheck_secs),
        confirm_count: u32::try_from(r.confirm_count).unwrap_or(1).max(1),
        auto_pause: r.auto_pause,
        thinking_budget: u32::try_from(r.thinking_budget).unwrap_or_default(),
    })
}

pub async fn save(db: &Db, s: &Settings) -> Result<(), sqlx::Error> {
    let (interval, recheck) = (s.interval.as_secs() as i64, s.recheck.as_secs() as i64);
    sqlx::query!(
        "UPDATE integration_settings SET mqtt_host = ?, mqtt_port = ?, mqtt_username = ?,
             mqtt_password = ?, ssh_host = ?, ssh_port = ?, ssh_user = ?, model_host = ?,
             model_port = ?, model_api_key = ?, model_name = ?, detect_enabled = ?,
             interval_secs = ?, recheck_secs = ?, confirm_count = ?, auto_pause = ?,
             thinking_budget = ?
         WHERE id = 1",
        s.mqtt_host,
        s.mqtt_port,
        s.mqtt_username,
        s.mqtt_password,
        s.ssh_host,
        s.ssh_port,
        s.ssh_user,
        s.model_host,
        s.model_port,
        s.model_api_key,
        s.model_name,
        s.detect_enabled,
        interval,
        recheck,
        s.confirm_count,
        s.auto_pause,
        s.thinking_budget,
    )
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_never_become_ssh_options() {
        assert!(valid_host("server-a.example.org"));
        assert!(valid_host("192.168.1.20"));
        assert!(valid_host("fe80::1"));
        assert!(!valid_host("-oProxyCommand=sh"));
        assert!(!valid_host("a b"));
        assert!(!valid_host(""));
        assert!(valid_user("pi"));
        assert!(!valid_user("-l"));
    }
}
