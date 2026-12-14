//! Watches the running print for failure: shows a vision model the camera frame and the job's
//! preview, and raises an alert after enough consecutive "failing" verdicts.

use std::time::Duration;

use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};

use crate::{
    accounts::User,
    app::AppState,
    cc2::{LinkState, PrinterSnapshot, model::MachineState},
    integrations::Settings,
    jobs::{self, Job, JobError, JobState},
    preview, store, tunnel,
};

/// How often the detector looks again while there is nothing to check.
const IDLE_POLL: Duration = Duration::from_secs(30);
/// The first layers show little more than an empty bed.
const MIN_LAYER: i64 = 2;
/// A large model on a Mac can take a while, longer still with its reasoning on.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_TOKENS: u32 = 2048;

const PROMPT: &str = "You are watching a 3D printer (FDM) through its camera. The first image \
is the current camera view of a print in progress, so the part is only partly printed. The \
second image, if present, is a render of the finished part, for its shape. Decide whether the \
print has failed: spaghetti (loose, tangled strands of filament), the part detached from the \
bed or knocked over, a large blob of plastic around the nozzle, or printing into mid-air. \
Normal partial progress, supports, brims and purge lines are not failures. Answer with JSON \
only: {\"failing\": true or false, \"reason\": \"one short sentence\"}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Fine(String),
    Failing(String),
    /// The model answered, but not with a verdict.
    Unclear(String),
    Unreachable(String),
    NoFrame(String),
}

impl Verdict {
    pub fn describe(&self) -> String {
        match self {
            Self::Fine(reason) => format!("Looks fine: {reason}"),
            Self::Failing(reason) => format!("Failing: {reason}"),
            Self::Unclear(text) => format!("No verdict in the answer: {text}"),
            Self::Unreachable(err) => format!("Model unreachable: {err}"),
            Self::NoFrame(err) => format!("No camera frame: {err}"),
        }
    }

    /// Whether the model server answered; `None` when it was not asked.
    fn reached(&self) -> Option<bool> {
        match self {
            Self::Fine(_) | Self::Failing(_) | Self::Unclear(_) => Some(true),
            Self::Unreachable(_) => Some(false),
            Self::NoFrame(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub job_id: i64,
    pub job_name: String,
    pub owner_id: Option<i64>,
    pub owner: String,
    pub reason: String,
    pub frame: Bytes,
    pub at: i64,
}

impl Alert {
    /// Whoever may pause the print may call its alert a false alarm. `control_any` is whether
    /// `user` holds `Permission::ControlPrint`, as every admin does.
    pub fn dismissable_by(&self, user: &User, control_any: bool) -> bool {
        control_any || self.owner_id == Some(user.id)
    }
}

/// What the dashboard and Home Assistant show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectorStatus {
    /// `None` until the model was first asked.
    pub reachable: Option<bool>,
    pub last_check: Option<i64>,
    pub last_result: String,
    /// Consecutive "failing" verdicts, for this job.
    pub streak: (i64, u32),
    /// Latched until the print ends or somebody calls it a false alarm.
    pub alert: Option<Alert>,
}

/// The streak after `verdict`, whether that raises the alert, and when to look next.
pub fn next(streak: u32, verdict: &Verdict, s: &Settings) -> (u32, bool, Duration) {
    let streak = match verdict {
        Verdict::Fine(_) => 0,
        Verdict::Failing(_) => streak + 1,
        _ => streak,
    };
    let alert = matches!(verdict, Verdict::Failing(_)) && streak >= s.confirm_count;
    let delay = if streak > 0 { s.recheck } else { s.interval };
    (streak, alert, delay)
}

/// Reads `{"failing": …, "reason": …}` out of the model's reply, after any reasoning it shows.
pub fn parse_verdict(reply: &str) -> Verdict {
    #[derive(Deserialize)]
    struct Answer {
        failing: bool,
        #[serde(default)]
        reason: String,
    }
    let text = reply
        .rfind("</think>")
        .map_or(reply, |end| &reply[end + "</think>".len()..]);
    let answer = match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => {
            serde_json::from_str::<Answer>(&text[start..=end]).ok()
        }
        _ => None,
    };
    match answer {
        Some(Answer {
            failing: true,
            reason,
        }) => Verdict::Failing(reason),
        Some(Answer { reason, .. }) => Verdict::Fine(reason),
        None => Verdict::Unclear(text.trim().chars().take(200).collect()),
    }
}

/// Whether the job's print is running and far enough along to judge.
pub fn printing_now(snapshot: &PrinterSnapshot, job: &Job) -> bool {
    match (&snapshot.link, &snapshot.status) {
        (LinkState::Registered, Some(status)) => {
            status.machine_status.state() == MachineState::Printing
                && status.print_status.filename == job.printer_filename()
                && status.print_status.current_layer >= MIN_LAYER
        }
        _ => false,
    }
}

/// One look at the print: the frame it judged, if any, and the verdict.
pub async fn check(state: &AppState, s: &Settings, job: Option<&Job>) -> (Option<Bytes>, Verdict) {
    let Some(camera) = &state.camera else {
        return (None, Verdict::NoFrame("the camera is turned off".into()));
    };
    let frame = match camera
        .snapshot(Duration::from_secs(2), Duration::from_secs(10))
        .await
    {
        Ok(frame) => frame,
        Err(err) => return (None, Verdict::NoFrame(err.to_string())),
    };
    let preview = match job {
        Some(job) => preview::for_job(&state.config.data_dir, job.id)
            .await
            .unwrap_or_else(|err| {
                tracing::warn!(job = job.id, %err, "no preview for the failure check");
                None
            }),
        None => None,
    };
    let verdict = ask(state, s, &frame, preview.as_deref()).await;
    (Some(frame), verdict)
}

async fn ask(state: &AppState, s: &Settings, frame: &[u8], preview: Option<&[u8]>) -> Verdict {
    let dir = tunnel::ssh_dir(&state.config.data_dir);
    let tunnel = match tunnel::open(&dir, s).await {
        Ok(tunnel) => tunnel,
        Err(err) => return Verdict::Unreachable(err.to_string()),
    };
    let image = |mime: &str, bytes: &[u8]| json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", BASE64.encode(bytes))}});
    let mut content = vec![
        json!({"type": "text", "text": PROMPT}),
        image("image/jpeg", frame),
    ];
    if let Some(preview) = preview {
        content.push(image("image/png", preview));
    }
    let body = json!({
        "model": s.model_name,
        "temperature": 0,
        "max_tokens": MAX_TOKENS,
        "messages": [{"role": "user", "content": content}],
    });
    let mut request = reqwest::Client::new()
        .post(format!("{}/v1/chat/completions", tunnel.base_url))
        .timeout(ANSWER_TIMEOUT)
        .json(&body);
    if !s.model_api_key.is_empty() {
        request = request.bearer_auth(&s.model_api_key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(err) => return Verdict::Unreachable(err.to_string()),
    };
    let status = response.status();
    let answer: Value = match response.json().await {
        Ok(answer) => answer,
        Err(err) => return Verdict::Unclear(format!("HTTP {status}: {err}")),
    };
    match answer["choices"][0]["message"]["content"].as_str() {
        Some(reply) if status.is_success() => parse_verdict(reply),
        _ => Verdict::Unclear(format!(
            "HTTP {status}: {}",
            answer.to_string().chars().take(200).collect::<String>()
        )),
    }
}

pub async fn run(state: AppState) {
    let mut wait = IDLE_POLL;
    loop {
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = state.detector_wake.notified() => {}
        }
        wait = step(&state).await.unwrap_or_else(|err| {
            tracing::warn!(%err, "failure check failed");
            IDLE_POLL
        });
    }
}

async fn step(state: &AppState) -> Result<Duration, JobError> {
    let job = jobs::in_state(&state.db, JobState::Printing)
        .await?
        .into_iter()
        .next();
    let printing = job.as_ref().map(|job| job.id);
    // A latched alert ends with its print.
    state.detector.send_if_modified(|status| {
        let ended = status
            .alert
            .as_ref()
            .is_some_and(|a| Some(a.job_id) != printing);
        if ended {
            status.alert = None;
        }
        ended
    });
    let settings = state.integrations.borrow().clone();
    let Some(job) = job else {
        return Ok(IDLE_POLL);
    };
    if !settings.detector_ready()
        || state.detector.borrow().alert.is_some()
        || !printing_now(&state.printer.snapshot(), &job)
    {
        return Ok(IDLE_POLL);
    }

    let (frame, verdict) = check(state, &settings, Some(&job)).await;
    let streak = match state.detector.borrow().streak {
        (id, streak) if id == job.id => streak,
        _ => 0,
    };
    let (streak, alert, delay) = next(streak, &verdict, &settings);
    // The answer can take minutes; a print stopped meanwhile needs no alert.
    let alert = alert && printing_now(&state.printer.snapshot(), &job);
    tracing::info!(job = job.id, streak, verdict = %verdict.describe(), "failure check");
    state.detector.send_modify(|status| {
        status.reachable = verdict.reached().or(status.reachable);
        status.last_check = Some(store::now());
        status.last_result = verdict.describe();
        status.streak = (job.id, streak);
        if let (true, Verdict::Failing(reason), Some(frame)) = (alert, &verdict, frame) {
            status.alert = Some(Alert {
                job_id: job.id,
                job_name: job.name.clone(),
                owner_id: job.owner_id(),
                owner: job
                    .owner
                    .as_ref()
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default(),
                reason: reason.clone(),
                frame,
                at: store::now(),
            });
        }
    });
    if alert && settings.auto_pause {
        match state.printer.client() {
            Some(client) => match client.pause().await {
                Ok(()) => tracing::warn!(job = job.id, "print paused: failure detected"),
                Err(err) => tracing::warn!(job = job.id, %err, "pausing a failing print failed"),
            },
            None => tracing::warn!(
                job = job.id,
                "cannot pause a failing print: printer offline"
            ),
        }
    }
    Ok(delay)
}

/// Clears the alert and starts counting afresh, for when the print is fine after all.
pub fn dismiss(state: &AppState) {
    state.detector.send_modify(|status| {
        status.alert = None;
        status.streak.1 = 0;
    });
    state.detector_wake.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            mqtt_host: String::new(),
            mqtt_port: 1883,
            mqtt_username: String::new(),
            mqtt_password: String::new(),
            ssh_host: String::new(),
            ssh_port: 22,
            ssh_user: String::new(),
            model_host: "mac".into(),
            model_port: 8000,
            model_api_key: String::new(),
            model_name: "m".into(),
            detect_enabled: true,
            interval: Duration::from_secs(300),
            recheck: Duration::from_secs(30),
            confirm_count: 2,
            auto_pause: false,
        }
    }

    #[test]
    fn two_failing_verdicts_in_a_row_raise_the_alert() {
        let s = settings();
        let fine = Verdict::Fine(String::new());
        let failing = Verdict::Failing("spaghetti".into());
        let down = Verdict::Unreachable("refused".into());

        assert_eq!(next(0, &fine, &s), (0, false, s.interval));
        assert_eq!(next(0, &failing, &s), (1, false, s.recheck));
        assert_eq!(next(1, &fine, &s), (0, false, s.interval), "fine resets");
        assert_eq!(
            next(1, &down, &s),
            (1, false, s.recheck),
            "unreachable keeps it"
        );
        assert_eq!(next(0, &down, &s), (0, false, s.interval));
        assert_eq!(next(1, &failing, &s), (2, true, s.recheck));
    }

    #[test]
    fn verdicts_are_read_from_untidy_replies() {
        assert_eq!(
            parse_verdict(r#"{"failing": false, "reason": "ok"}"#),
            Verdict::Fine("ok".into())
        );
        assert_eq!(
            parse_verdict(
                "<think>{\"failing\": false} maybe?</think>\nSure:\n```json\n{\"failing\": true, \"reason\": \"strands\"}\n```"
            ),
            Verdict::Failing("strands".into())
        );
        assert!(matches!(parse_verdict("no idea"), Verdict::Unclear(_)));
        assert!(matches!(parse_verdict("} {"), Verdict::Unclear(_)));
    }
}
