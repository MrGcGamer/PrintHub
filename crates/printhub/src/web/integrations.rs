//! The admin's Integrations page (Home Assistant, the model and the SSH tunnel to it), and the
//! failure alert on the dashboard.

use std::time::{Duration, Instant};

use askama::Template;
use axum::{
    Form,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;

use super::{
    AppState,
    error::{AppError, render},
    session::{AdminUser, CurrentUser},
    views::{Outcome, format_time},
};
use crate::{
    accounts::{self, Permission, User},
    detector::{self, Alert, DetectorStatus},
    integrations::{self, Settings, valid_host, valid_user},
    jobs::{self, JobState},
    store, tunnel,
};

#[derive(Template)]
#[template(path = "integrations.html")]
struct IntegrationsPage {
    user: Option<User>,
    s: Settings,
    interval_minutes: u64,
    recheck_seconds: u64,
    has_mqtt_password: bool,
    has_api_key: bool,
    /// Only once an SSH server is set: generating it needs `ssh-keygen`.
    public_key: Option<String>,
    authorized_line: String,
    fingerprints: String,
    status_line: String,
    notice: Option<&'static str>,
    test: TestResult,
    models: ModelChoice,
    error: Option<String>,
}

/// The model field: a choice among what the server listed, or a text field while no list is
/// known. *Load models* replaces it with a fresh one.
#[derive(Template)]
#[template(path = "integrations_models.html")]
struct ModelChoice {
    current: String,
    options: Vec<ModelOption>,
    note: Option<String>,
}

struct ModelOption {
    name: String,
    listed: bool,
    selected: bool,
}

impl ModelChoice {
    /// The saved model stays a choice even when the server no longer lists it, so saving the
    /// page never switches it silently.
    fn new(current: &str, listed: &[String], note: Option<String>) -> Self {
        let mut options: Vec<ModelOption> = listed
            .iter()
            .map(|name| ModelOption {
                selected: name == current,
                name: name.clone(),
                listed: true,
            })
            .collect();
        if !listed.is_empty() && !current.is_empty() && !options.iter().any(|o| o.selected) {
            options.insert(
                0,
                ModelOption {
                    name: current.to_owned(),
                    listed: false,
                    selected: true,
                },
            );
        }
        Self {
            current: current.to_owned(),
            options,
            note,
        }
    }
}

/// The outcome of *Test the model now*. While the test runs it asks for itself again every two
/// seconds, so the answer appears without a reload and survives leaving the page.
#[derive(Template)]
#[template(path = "integrations_test.html")]
struct TestResult {
    at: String,
    running: bool,
    result: Option<String>,
}

impl TestResult {
    fn of(state: &AppState) -> Self {
        match state.detector.borrow().last_test.clone() {
            Some((started, result)) => Self {
                at: format_time(started),
                running: result.is_none(),
                result,
            },
            None => Self {
                at: String::new(),
                running: false,
                result: None,
            },
        }
    }
}

async fn view(
    state: &AppState,
    user: User,
    notice: Option<&'static str>,
    error: Option<String>,
) -> Result<Response, AppError> {
    let s = state.integrations.borrow().clone();
    let dir = tunnel::ssh_dir(&state.config.data_dir);
    let public_key = if s.ssh_host.is_empty() {
        None
    } else {
        Some(
            tunnel::public_key(&dir)
                .await
                .unwrap_or_else(|err| format!("No key: {err}")),
        )
    };
    let authorized_line = match &public_key {
        Some(key) => format!(
            r#"restrict,port-forwarding,permitopen="{}:{}" {key}"#,
            tunnel::url_host(&s.model_host),
            s.model_port
        ),
        None => String::new(),
    };
    let status = state.detector.borrow().clone();
    let status_line = match status.last_check {
        None => "No check has run since PrintHub started.".into(),
        Some(at) => format!("Last check {}: {}", format_time(at), status.last_result),
    };
    let models = ModelChoice::new(&s.model_name, &state.detector.borrow().models, None);
    let page = IntegrationsPage {
        user: Some(user),
        interval_minutes: s.interval.as_secs() / 60,
        recheck_seconds: s.recheck.as_secs(),
        has_mqtt_password: !s.mqtt_password.is_empty(),
        has_api_key: !s.model_api_key.is_empty(),
        public_key,
        authorized_line,
        fingerprints: tunnel::host_fingerprints(&dir).await,
        status_line,
        s,
        notice,
        test: TestResult::of(state),
        models,
        error: error.clone(),
    };
    let code = if error.is_some() {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    Ok((code, render(&page)?).into_response())
}

pub async fn integrations_page(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Query(outcome): Query<Outcome>,
) -> Result<Response, AppError> {
    let notice = outcome.done.as_deref().and_then(|code| match code {
        "saved" => Some("Settings saved."),
        "forgotten" => {
            Some("Host key forgotten: the next connection trusts whatever key the server shows.")
        }
        _ => None,
    });
    view(&state, admin.user, notice, None).await
}

/// Checkboxes are sent only when ticked. Secrets left blank keep the stored value.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct IntegrationsForm {
    mqtt_host: String,
    mqtt_port: String,
    mqtt_username: String,
    mqtt_password: String,
    ssh_host: String,
    ssh_port: String,
    ssh_user: String,
    model_host: String,
    model_port: String,
    model_api_key: String,
    model_name: String,
    detect_enabled: Option<String>,
    interval_minutes: String,
    recheck_seconds: String,
    confirm_count: String,
    auto_pause: Option<String>,
    thinking_budget: String,
}

impl IntegrationsForm {
    fn settings(self, current: &Settings) -> Result<Settings, String> {
        fn number<T: std::str::FromStr + PartialOrd>(
            raw: &str,
            range: std::ops::RangeInclusive<T>,
            what: &str,
        ) -> Result<T, String> {
            raw.trim()
                .parse()
                .ok()
                .filter(|n| range.contains(n))
                .ok_or_else(|| format!("Enter {what}."))
        }
        let host = |raw: &str, what: &str| {
            let host = raw.trim().to_owned();
            if host.is_empty() || valid_host(&host) {
                Ok(host)
            } else {
                Err(format!(
                    "{what} may only hold letters, digits, dots, dashes and colons."
                ))
            }
        };
        let keep = |new: String, old: &str| {
            if new.is_empty() { old.to_owned() } else { new }
        };
        let s = Settings {
            mqtt_host: host(&self.mqtt_host, "The broker host")?,
            mqtt_port: number(&self.mqtt_port, 1..=65535, "the broker port, 1 to 65535")?,
            mqtt_username: self.mqtt_username.trim().to_owned(),
            mqtt_password: keep(self.mqtt_password, &current.mqtt_password),
            ssh_host: host(&self.ssh_host, "The SSH server")?,
            ssh_port: number(&self.ssh_port, 1..=65535, "the SSH port, 1 to 65535")?,
            ssh_user: self.ssh_user.trim().to_owned(),
            model_host: host(&self.model_host, "The model host")?,
            model_port: number(&self.model_port, 1..=65535, "the model port, 1 to 65535")?,
            model_api_key: keep(self.model_api_key.trim().to_owned(), &current.model_api_key),
            model_name: self.model_name.trim().to_owned(),
            detect_enabled: self.detect_enabled.is_some(),
            interval: Duration::from_secs(
                60 * number(
                    &self.interval_minutes,
                    1..=1440,
                    "a check interval of 1 to 1440 minutes",
                )?,
            ),
            recheck: Duration::from_secs(number(
                &self.recheck_seconds,
                5..=3600,
                "a recheck of 5 to 3600 seconds",
            )?),
            confirm_count: number(&self.confirm_count, 1..=10, "1 to 10 verdicts in a row")?,
            auto_pause: self.auto_pause.is_some(),
            thinking_budget: number(
                &self.thinking_budget,
                0..=detector::MAX_THINKING,
                &format!(
                    "a reasoning budget of 0 to {} tokens",
                    detector::MAX_THINKING
                ),
            )?,
        };
        if !s.ssh_host.is_empty() && !valid_user(&s.ssh_user) {
            return Err("Enter the SSH user name.".into());
        }
        if s.detect_enabled && (s.model_host.is_empty() || s.model_name.is_empty()) {
            return Err("Enter the model's host and name to turn detection on.".into());
        }
        Ok(s)
    }
}

pub async fn save(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Form(form): Form<IntegrationsForm>,
) -> Result<Response, AppError> {
    let current = state.integrations.borrow().clone();
    let settings = match form.settings(&current) {
        Ok(settings) => settings,
        Err(error) => return view(&state, admin.user, None, Some(error)).await,
    };
    integrations::save(&state.db, &settings).await?;
    state.integrations.send_replace(settings);
    state.detector_wake.notify_one();
    Ok(Redirect::to("/admin/integrations?done=saved").into_response())
}

/// Asks the model server what it offers, with the settings as they stand in the form, saved or
/// not, and answers with a fresh model field.
pub async fn load_models(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Form(mut form): Form<IntegrationsForm>,
) -> Result<Response, AppError> {
    // Detection may already be ticked while no model is chosen; that rule is for saving.
    form.detect_enabled = None;
    let chosen = form.model_name.trim().to_owned();
    let current = state.integrations.borrow().clone();
    let choice = match form.settings(&current) {
        Err(error) => ModelChoice::new(&chosen, &[], Some(error)),
        Ok(s) if s.model_host.is_empty() => {
            ModelChoice::new(&chosen, &[], Some("Enter the model's host first.".into()))
        }
        Ok(s) => match detector::models(&state, &s).await {
            Ok(Some(models)) => {
                let choice = ModelChoice::new(&chosen, &models, None);
                state.detector.send_modify(|status| status.models = models);
                choice
            }
            Ok(None) => ModelChoice::new(
                &chosen,
                &[],
                Some("The server answered but lists no models. Enter the name by hand.".into()),
            ),
            Err(err) => ModelChoice::new(
                &chosen,
                &[],
                Some(format!("The model server did not answer: {err}")),
            ),
        },
    };
    Ok(render(&choice)?.into_response())
}

/// Starts one check against the current camera frame, in the background so it finishes even
/// if the admin leaves the page. It neither counts towards an alert nor reaches Home Assistant.
pub async fn start_test(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Response, AppError> {
    let running = matches!(state.detector.borrow().last_test, Some((_, None)));
    if !running {
        let settings = state.integrations.borrow().clone();
        let job = jobs::in_state(&state.db, JobState::Printing)
            .await?
            .into_iter()
            .next();
        state
            .detector
            .send_modify(|status| status.last_test = Some((store::now(), None)));
        let state = state.clone();
        tokio::spawn(async move {
            let (result, reached) =
                if settings.model_host.is_empty() || settings.model_name.is_empty() {
                    ("Save the model's host and name first.".to_owned(), None)
                } else {
                    let started = Instant::now();
                    let (_, verdict) = detector::check(&state, &settings, job.as_ref()).await;
                    let text = format!(
                        "{} ({:.1} s{})",
                        verdict.describe(),
                        started.elapsed().as_secs_f64(),
                        job.as_ref()
                            .map(|job| format!(", while printing job {}", job.id))
                            .unwrap_or_default()
                    );
                    (text, verdict.reached())
                };
            // The test says as much about the model being up as a check does.
            state.detector.send_modify(|status| {
                status.reachable = reached.or(status.reachable);
                if let Some((_, slot)) = &mut status.last_test {
                    *slot = Some(result);
                }
            });
        });
    }
    Ok(render(&TestResult::of(&state))?.into_response())
}

pub async fn test_result(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Response, AppError> {
    Ok(render(&TestResult::of(&state))?.into_response())
}

pub async fn forget_host(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Response, AppError> {
    tunnel::forget_hosts(&tunnel::ssh_dir(&state.config.data_dir))
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Redirect::to("/admin/integrations?done=forgotten").into_response())
}

/// The frame that raised the alert.
pub async fn alert_frame(
    State(state): State<AppState>,
    _current: CurrentUser,
) -> Result<Response, AppError> {
    let frame = state
        .detector
        .borrow()
        .alert
        .as_ref()
        .map(|alert| alert.frame.clone())
        .ok_or(AppError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        frame,
    )
        .into_response())
}

/// The failure alert above the dashboard, also sent over the printer's event stream so an open
/// dashboard shows it without a reload.
#[derive(Template)]
#[template(path = "alert_banner.html")]
pub struct AlertBanner {
    pub alert: Option<AlertView>,
}

pub struct AlertView {
    job_id: i64,
    job_name: String,
    owner: String,
    reason: String,
    at: String,
    may_dismiss: bool,
}

impl AlertBanner {
    /// `control_any` is whether `user` holds `Permission::ControlPrint`.
    pub fn new(alert: Option<&Alert>, user: &User, control_any: bool) -> Self {
        Self {
            alert: alert.map(|alert| AlertView {
                job_id: alert.job_id,
                job_name: alert.job_name.clone(),
                owner: alert.owner.clone(),
                reason: alert.reason.clone(),
                at: format_time(alert.at),
                may_dismiss: alert.dismissable_by(user, control_any),
            }),
        }
    }
}

/// The dashboard's line under the camera about the failure checks; empty while they are off.
#[derive(Template)]
#[template(source = "{{ text }}", ext = "html")]
pub struct CheckLine {
    text: String,
}

impl CheckLine {
    pub fn new(s: &Settings, status: &DetectorStatus) -> Self {
        let last = match status.last_check {
            Some(at) => format!("last check {}: {}", format_time(at), status.last_result),
            None => "no check yet".to_owned(),
        };
        let text = match (s.detect_enabled, status.reachable) {
            (false, _) => String::new(),
            (true, Some(false)) => format!("AI check: the model server is unreachable; {last}"),
            (true, _) => format!("AI check: {last}"),
        };
        Self { text }
    }
}

pub async fn dismiss(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Response, AppError> {
    let alert = state.detector.borrow().alert.clone();
    if let Some(alert) = alert {
        let control_any =
            accounts::has_permission(&state.db, &current.user, Permission::ControlPrint).await?;
        if !alert.dismissable_by(&current.user, control_any) {
            return Err(AppError::Forbidden);
        }
        tracing::info!(username = %current.user.username, job = alert.job_id, "failure alert dismissed");
        detector::dismiss(&state);
    }
    Ok(Redirect::to("/").into_response())
}
