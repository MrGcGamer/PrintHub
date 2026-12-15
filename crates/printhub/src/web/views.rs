//! Display-ready values for templates, so templates hold no formatting logic.

use serde::Deserialize;

use crate::{
    accounts::User,
    cc2::{
        LinkState, PrinterSnapshot,
        model::{Heater, MachineState, StatusView, TrayState, printing_sub_status as sub},
    },
    inventory::{self, Binding, Spool},
    jobs::MountedNozzle,
};

/// What a redirect tells the page it lands on, as `?done=` and `?problem=`. Pages map these
/// fixed codes to their own text, so a crafted link cannot put text of the sender's choosing on
/// the page.
#[derive(Deserialize)]
pub struct Outcome {
    pub done: Option<String>,
    pub problem: Option<String>,
}

pub struct PrinterCard {
    pub connected: bool,
    pub link: String,
    /// When the printer was last connected, while it is not connected now.
    pub last_seen: Option<String>,
    pub state: String,
    pub busy: bool,
    pub paused: bool,
    pub progress: Option<i64>,
    pub filename: String,
    pub layers: Option<String>,
    pub remaining: Option<String>,
    /// Wall-clock time the print should end, from `remaining`.
    pub finish: Option<String>,
    pub nozzle: Option<Temperature>,
    /// The mounted nozzle as people recorded it; the printer does not report it.
    pub nozzle_size: String,
    /// Who recorded it and when; `None` while the size is only assumed.
    pub nozzle_note: Option<String>,
    pub bed: Option<Temperature>,
    pub trays: Vec<TrayView>,
    pub can_control: bool,
    /// The chamber light, when the printer has reported its state.
    pub light: Option<bool>,
    /// *Raise the bed*, while it is on offer to this user.
    pub bed_raise: Option<BedRaise>,
    /// Whether this user may record the mounted nozzle; set by the caller, false from `new`.
    pub can_record_nozzle: bool,
}

pub struct Temperature {
    pub current: String,
    /// Absent while the heater is off.
    pub target: Option<String>,
    /// How far towards the target, 0–100; an SVG width, so a plain number.
    pub percent: i64,
    pub at_target: bool,
}

pub struct TrayView {
    pub canvas_id: i64,
    pub tray_id: i64,
    pub label: String,
    pub material: String,
    /// Always a valid `#RRGGBB`: it is written into an SVG attribute.
    pub color: String,
    pub state: &'static str,
    pub loaded: bool,
    pub spool: Option<TraySpool>,
}

pub struct TraySpool {
    pub id: i64,
    pub name: String,
    pub remaining: String,
    /// The tray reports a material other than the spool's.
    pub mismatch: bool,
}

impl PrinterCard {
    pub fn new(
        snapshot: &PrinterSnapshot,
        user: &User,
        may_control: bool,
        bindings: &[Binding],
        mounted: &MountedNozzle,
        total_layers: Option<i64>,
        bed_raised: Option<&BedRaiseRequest>,
    ) -> Self {
        let nozzle_size = format!("{} mm", mounted.nozzle.as_str());
        let nozzle_note = mounted.recorded.as_ref().map(|record| {
            format!(
                "recorded by {}, {}",
                record.by.as_deref().unwrap_or("a deleted user"),
                format_time(record.at)
            )
        });
        let connected = snapshot.link == LinkState::Registered;
        let link = match &snapshot.link {
            LinkState::Registered => "Connected".to_owned(),
            LinkState::Connecting => "Connecting".to_owned(),
            LinkState::Discovering(_) => "Looking for the printer".to_owned(),
            LinkState::Rejected(reason) => format!("Refused: {reason}"),
            LinkState::Disconnected(_) => "Disconnected".to_owned(),
        };
        let last_seen = (!connected)
            .then_some(snapshot.last_seen)
            .flatten()
            .map(format_time);
        let trays = trays(snapshot, bindings);

        let Some(status) = &snapshot.status else {
            return Self {
                connected,
                link,
                last_seen,
                state: "Waiting for the printer".to_owned(),
                busy: false,
                paused: false,
                progress: None,
                filename: String::new(),
                layers: None,
                remaining: None,
                finish: None,
                nozzle: None,
                nozzle_size,
                nozzle_note,
                bed: None,
                trays,
                can_control: false,
                light: None,
                bed_raise: None,
                can_record_nozzle: false,
            };
        };

        let machine = &status.machine_status;
        let print = &status.print_status;
        let busy = machine.state() == MachineState::Printing;
        let finished =
            machine.state() == MachineState::Idle && machine.sub_status == sub::COMPLETED;
        let can_control = connected && (user.is_admin() || may_control);
        Self {
            connected,
            link,
            last_seen,
            state: state_label(status),
            busy,
            paused: busy && matches!(machine.sub_status, sub::PAUSED | sub::PAUSED_ALT),
            progress: (busy || finished).then_some(machine.progress.clamp(0, 100)),
            filename: print.filename.clone(),
            layers: layer_line(print.current_layer, print.total_layer, total_layers),
            remaining: (busy && print.remaining_time_sec > 0)
                .then(|| human_duration(print.remaining_time_sec)),
            finish: (busy && print.remaining_time_sec > 0)
                .then(|| clock(jiff::Timestamp::now().as_second() + print.remaining_time_sec)),
            nozzle: Some(temperature_view(&status.extruder)),
            nozzle_size,
            nozzle_note,
            bed: Some(temperature_view(&status.heater_bed)),
            trays,
            can_control,
            light: connected.then_some(status.led.status > 0),
            bed_raise: can_control.then(|| bed_raise(status, bed_raised)).flatten(),
            can_record_nozzle: false,
        }
    }
}

/// How much *Raise the bed* adds to the bed's target, once per print.
pub const BED_RAISE: i64 = 10;
/// OrcaSlicer sets the bed again as layer 2 starts, which would undo an earlier raise; one more
/// layer covers the firmware counting layers differently from the slicer (unverified).
pub const BED_RAISE_FROM_LAYER: i64 = 3;

/// *Raise the bed* asked for one print, as `print_key`, and whether it has been sent yet.
#[derive(Debug, Clone, PartialEq)]
pub struct BedRaiseRequest {
    pub key: String,
    pub sent: bool,
}

/// What *Raise the bed* offers for the print running now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BedRaise {
    /// From `BED_RAISE_FROM_LAYER` on: raise the bed now, to this target.
    Now(i64),
    /// Before it: ask now, and the bed goes up once the print reaches that layer.
    Later,
    /// Asked before that layer, not sent yet.
    Waiting,
}

impl BedRaise {
    pub fn label(&self) -> String {
        match self {
            Self::Now(target) => format!("Bed to {target} °C"),
            Self::Later => format!("Bed +{BED_RAISE} °C at layer {BED_RAISE_FROM_LAYER}"),
            Self::Waiting => format!("Bed goes +{BED_RAISE} °C at layer {BED_RAISE_FROM_LAYER}"),
        }
    }

    pub fn confirm(&self) -> String {
        match self {
            Self::Now(target) => format!(
                "Raise the bed to {target} °C for the rest of this print? It works once per print."
            ),
            _ => format!(
                "Raise the bed {BED_RAISE} °C above the slicer's temperature as layer \
                 {BED_RAISE_FROM_LAYER} starts, for the rest of this print? It works once per print."
            ),
        }
    }

    /// For the bed's own panel, where *Bed* is already said.
    pub fn short(&self) -> String {
        match self {
            Self::Now(_) | Self::Later => format!("+{BED_RAISE} °C"),
            Self::Waiting => format!("+{BED_RAISE} °C at layer {BED_RAISE_FROM_LAYER}"),
        }
    }

    pub fn waiting(&self) -> bool {
        *self == Self::Waiting
    }
}

/// Tells one print from the next, even a retry of the same job under the same filename.
pub fn print_key(status: &StatusView) -> String {
    format!(
        "{} {}",
        status.print_status.filename, status.print_status.uuid
    )
}

/// What *Raise the bed* offers: only while printing with the bed heating, and only until it has
/// been sent for this print. A request for an earlier print counts for nothing.
pub fn bed_raise(status: &StatusView, request: Option<&BedRaiseRequest>) -> Option<BedRaise> {
    let target = status.heater_bed.target.round() as i64;
    if status.machine_status.state() != MachineState::Printing || target <= 0 {
        return None;
    }
    match request.filter(|request| request.key == print_key(status)) {
        Some(request) if request.sent => None,
        Some(_) => Some(BedRaise::Waiting),
        None if status.print_status.current_layer >= BED_RAISE_FROM_LAYER => {
            Some(BedRaise::Now(target + BED_RAISE))
        }
        None => Some(BedRaise::Later),
    }
}

/// The bed target to send now for a waiting request, once the print has reached the layer.
pub fn bed_raise_due(status: &StatusView, request: Option<&BedRaiseRequest>) -> Option<i64> {
    (bed_raise(status, request) == Some(BedRaise::Waiting)
        && status.print_status.current_layer >= BED_RAISE_FROM_LAYER)
        .then(|| status.heater_bed.target.round() as i64 + BED_RAISE)
}

/// Firmware 02.01.00.00 counts `current_layer` up but leaves `total_layer` at 0, so the total
/// comes from `web::layer_total` instead.
fn layer_line(current: i64, total: i64, total_layers: Option<i64>) -> Option<String> {
    if current <= 0 {
        return None;
    }
    match (total > 0)
        .then_some(total)
        .or(total_layers.filter(|n| *n > 0))
    {
        Some(total) => Some(format!("{current} of {total}")),
        None => Some(current.to_string()),
    }
}

pub fn state_label(status: &StatusView) -> String {
    let machine = &status.machine_status;
    let label = match machine.state() {
        MachineState::Printing => match machine.sub_status {
            sub::PAUSED | sub::PAUSED_ALT => "Paused",
            sub::PAUSING => "Pausing",
            sub::RESUMING => "Resuming",
            sub::STOPPING => "Stopping",
            sub::STOPPED => "Stopped",
            sub::EXTRUDER_PREHEATING | sub::EXTRUDER_PREHEATING_ALT => "Heating the nozzle",
            sub::BED_PREHEATING | sub::BED_PREHEATING_ALT => "Heating the bed",
            sub::HOMING | sub::HOMING_COMPLETED => "Homing",
            sub::AUTO_LEVELING | sub::AUTO_LEVELING_COMPLETED => "Levelling the bed",
            _ => "Printing",
        },
        MachineState::Idle if machine.sub_status == sub::COMPLETED => "Finished",
        MachineState::Idle => "Idle",
        MachineState::Initializing => "Starting up",
        MachineState::FilamentOperating => "Loading or unloading filament",
        MachineState::AutoLeveling => "Levelling the bed",
        MachineState::PidCalibrating => "Calibrating heaters",
        MachineState::ResonanceTesting => "Measuring resonance",
        MachineState::SelfChecking => "Running a self-check",
        MachineState::Updating => "Updating firmware",
        MachineState::Homing => "Homing",
        MachineState::FileTransferring => "Receiving a file",
        MachineState::VideoComposing => "Rendering a timelapse",
        MachineState::ExtruderOperating => "Extruder maintenance",
        MachineState::EmergencyStop => "Emergency stop",
        MachineState::PowerLossRecovery => "Recovering from power loss",
        MachineState::Unknown(code) => return format!("Unknown state {code}"),
    };
    label.to_owned()
}

pub fn trays(snapshot: &PrinterSnapshot, bindings: &[Binding]) -> Vec<TrayView> {
    let Some(canvas) = &snapshot.canvas else {
        return Vec::new();
    };
    canvas
        .canvas_list
        .iter()
        .flat_map(|unit| {
            unit.tray_list.iter().map(move |tray| {
                let canvas_id = i64::from(unit.canvas_id);
                let tray_id = i64::from(tray.tray_id);
                let loaded = tray.has_filament();
                let name = if tray.filament_name.is_empty() {
                    &tray.filament_type
                } else {
                    &tray.filament_name
                };
                let spool = bindings
                    .iter()
                    .find(|binding| binding.canvas_id == canvas_id && binding.tray_id == tray_id)
                    .map(|binding| TraySpool {
                        id: binding.spool.id,
                        name: spool_name(&binding.spool),
                        remaining: grams(binding.spool.remaining_grams),
                        mismatch: loaded
                            && !tray.filament_type.trim().is_empty()
                            && !inventory::material_matches(tray, &binding.spool.material),
                    });
                TrayView {
                    canvas_id,
                    tray_id,
                    label: tray_label(canvas_id, tray_id),
                    material: if loaded { name.clone() } else { String::new() },
                    color: safe_color(&tray.filament_color),
                    state: match tray.state() {
                        TrayState::Empty => "empty",
                        TrayState::Loaded => "loaded",
                        TrayState::Active => "in use",
                        TrayState::Unknown(_) => "unknown",
                    },
                    loaded,
                    spool,
                }
            })
        })
        .collect()
}

pub use crate::inventory::tray_label;

pub fn spool_name(spool: &Spool) -> String {
    [&spool.brand, &spool.material, &spool.color_name]
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn grams(grams: f64) -> String {
    format!("{grams:.0} g")
}

pub fn safe_color(raw: &str) -> String {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{hex}")
    } else {
        "#888888".to_owned()
    }
}

fn temperature_view(heater: &Heater) -> Temperature {
    let heating = heater.target > 0.0;
    Temperature {
        current: format!("{:.0}", heater.temperature),
        target: heating.then(|| format!("{:.0}", heater.target)),
        percent: if heating {
            (heater.temperature / heater.target * 100.0).clamp(0.0, 100.0) as i64
        } else {
            0
        },
        // Firmware holds a heater within a degree or two of its target.
        at_target: heating && (heater.temperature - heater.target).abs() <= 2.0,
    }
}

pub fn human_duration(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "under a minute".to_owned(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn format_time(unix: i64) -> String {
    local(unix, "%Y-%m-%d %H:%M")
}

fn clock(unix: i64) -> String {
    local(unix, "%H:%M")
}

fn local(unix: i64, format: &str) -> String {
    jiff::Timestamp::from_second(unix)
        .map(|ts| {
            ts.to_zoned(jiff::tz::TimeZone::system())
                .strftime(format)
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_layer_line_falls_back_to_the_job() {
        use super::layer_line;
        assert_eq!(layer_line(29, 267, None).as_deref(), Some("29 of 267"));
        assert_eq!(layer_line(29, 0, Some(267)).as_deref(), Some("29 of 267"));
        assert_eq!(layer_line(29, 0, None).as_deref(), Some("29"));
        assert_eq!(layer_line(29, 0, Some(0)).as_deref(), Some("29"));
        assert_eq!(layer_line(0, 0, Some(267)), None, "not printing yet");
    }

    use super::*;
    use crate::cc2::model::MachineStatus;

    fn status(code: i64, sub_status: i64) -> StatusView {
        StatusView {
            machine_status: MachineStatus {
                status: code,
                sub_status,
                ..MachineStatus::default()
            },
            ..StatusView::default()
        }
    }

    #[test]
    fn the_bed_is_raised_from_the_third_layer_once_per_print() {
        let mut printing = status(2, 2075);
        printing.print_status.filename = "cube-7.gcode".into();
        printing.print_status.uuid = "task-1".into();
        printing.print_status.current_layer = 2;
        printing.heater_bed.target = 60.0;
        let asked = BedRaiseRequest {
            key: print_key(&printing),
            sent: false,
        };
        let sent = BedRaiseRequest {
            sent: true,
            ..asked.clone()
        };

        assert_eq!(bed_raise(&printing, None), Some(BedRaise::Later));
        assert_eq!(bed_raise(&printing, Some(&asked)), Some(BedRaise::Waiting));
        assert_eq!(
            bed_raise_due(&printing, Some(&asked)),
            None,
            "layer 2 would undo it"
        );

        printing.print_status.current_layer = 3;
        assert_eq!(bed_raise(&printing, None), Some(BedRaise::Now(70)));
        assert_eq!(bed_raise_due(&printing, Some(&asked)), Some(70));
        assert_eq!(bed_raise(&printing, Some(&sent)), None, "raised already");
        assert_eq!(bed_raise_due(&printing, Some(&sent)), None);

        let mut retry = printing.clone();
        retry.print_status.uuid = "task-2".into();
        assert_eq!(
            bed_raise(&retry, Some(&sent)),
            Some(BedRaise::Now(70)),
            "same file, new print"
        );
        assert_eq!(
            bed_raise_due(&retry, Some(&asked)),
            None,
            "asked for another print"
        );

        printing.heater_bed.target = 0.0;
        assert_eq!(bed_raise(&printing, None), None, "bed off");
    }

    #[test]
    fn labels_depend_on_state_before_sub_status() {
        assert_eq!(state_label(&status(2, sub::PAUSED)), "Paused");
        assert_eq!(state_label(&status(1, sub::COMPLETED)), "Finished");
        assert_eq!(state_label(&status(1, 0)), "Idle");
        // 2075 means "printing" only while printing; under updating it means "update failed".
        assert_eq!(state_label(&status(9, 2075)), "Updating firmware");
        assert_eq!(state_label(&status(42, 0)), "Unknown state 42");
    }

    #[test]
    fn durations_round_up_to_the_minute() {
        assert_eq!(human_duration(0), "under a minute");
        assert_eq!(human_duration(1), "1 min");
        assert_eq!(human_duration(3600), "1 h");
        assert_eq!(human_duration(5 * 3600 + 61), "5 h 2 min");
    }

    #[test]
    fn heater_bars_fill_towards_the_target() {
        let heater = |temperature, target| {
            temperature_view(&Heater {
                temperature,
                target,
            })
        };
        let warming = heater(105.0, 210.0);
        assert_eq!((warming.percent, warming.at_target), (50, false));
        let holding = heater(209.0, 210.0);
        assert_eq!((holding.percent, holding.at_target), (99, true));
        assert_eq!(
            heater(215.0, 210.0).percent,
            100,
            "overshoot stays in the bar"
        );
        let off = heater(60.0, 0.0);
        assert_eq!((off.target, off.at_target), (None, false));
    }

    #[test]
    fn colors_are_sanitised() {
        assert_eq!(safe_color("#2850DF"), "#2850DF");
        assert_eq!(safe_color("2850df"), "#2850df");
        assert_eq!(safe_color("\" onload=\"x"), "#888888");
        assert_eq!(safe_color(""), "#888888");
    }

    #[test]
    fn tray_labels_letter_the_unit() {
        assert_eq!(tray_label(0, 0), "A1");
        assert_eq!(tray_label(1, 3), "B4");
    }
}
