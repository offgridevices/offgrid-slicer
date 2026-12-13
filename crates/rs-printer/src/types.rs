//! Typed views of SDCP V3 messages.
//!
//! Every struct keeps the message it came from in `raw`, and fields are read
//! leniently (a number may arrive as a string, a field may be missing), so a
//! firmware update that adds or retypes fields does not break parsing.

use serde_json::Value;

pub(crate) fn int(v: &Value, key: &str) -> Option<i64> {
    match v.get(key)? {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

pub(crate) fn float(v: &Value, key: &str) -> Option<f64> {
    match v.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    match v.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|i| match i {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect(),
        _ => Vec::new(),
    }
}

/// Which network stack a printer speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// SDCP V3 over WebSocket (port 3030). Saturn 4 Ultra.
    SdcpV3,
    /// SDCP V1 over MQTT (Saturn 3 Ultra, Mars 4 Ultra). Upload only, by
    /// [`crate::sdcp_v1`].
    SdcpV1,
    /// ELEGOO HTTP REST on port 8080, found by mDNS. Read-only support.
    Elegoo5,
    /// Answered discovery with a version we do not know.
    Unknown,
}

/// A printer found on the network.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredPrinter {
    /// Address the reply came from; connect here.
    pub ip: std::net::IpAddr,
    pub protocol: Protocol,
    /// Envelope `Id` from discovery (connection/machine UUID).
    pub id: String,
    /// User-visible printer name.
    pub name: String,
    /// Model, e.g. "Saturn 4 Ultra".
    pub machine_name: String,
    pub brand_name: String,
    /// IP the printer reports for itself (may differ behind NAT).
    pub mainboard_ip: String,
    /// Mainboard ID used in SDCP topics.
    pub mainboard_id: String,
    pub protocol_version: String,
    pub firmware_version: String,
    /// The reply as received.
    pub raw: Value,
}

impl DiscoveredPrinter {
    /// Parse an SDCP discovery reply (V3 `Data.*` or V1 `Data.Attributes.*`).
    pub fn from_sdcp_reply(ip: std::net::IpAddr, raw: Value) -> Option<Self> {
        let data = raw.get("Data")?;
        let attrs = data.get("Attributes").unwrap_or(data);
        let field = |k: &str| text(data, k).or_else(|| text(attrs, k)).unwrap_or_default();
        let protocol_version = field("ProtocolVersion");
        let mainboard_id = field("MainboardID");
        if mainboard_id.is_empty() && protocol_version.is_empty() {
            return None;
        }
        let protocol = match protocol_version.as_str() {
            v if v.starts_with("V3.") => Protocol::SdcpV3,
            v if v.starts_with("V1.") => Protocol::SdcpV1,
            _ => Protocol::Unknown,
        };
        Some(Self {
            ip,
            protocol,
            id: text(&raw, "Id").unwrap_or_default(),
            name: field("Name"),
            machine_name: field("MachineName"),
            brand_name: field("BrandName"),
            mainboard_ip: field("MainboardIP"),
            mainboard_id,
            protocol_version,
            firmware_version: field("FirmwareVersion"),
            raw,
        })
    }
}

/// `Status.CurrentStatus[n]`: what the machine as a whole is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineState {
    Idle,
    Printing,
    FileTransferring,
    ExposureTesting,
    DevicesTesting,
    /// 8: not in the public spec.
    CheckingFile,
    Unknown(i64),
}

impl MachineState {
    pub fn from_code(code: i64) -> Self {
        match code {
            0 => Self::Idle,
            1 => Self::Printing,
            2 => Self::FileTransferring,
            3 => Self::ExposureTesting,
            4 => Self::DevicesTesting,
            8 => Self::CheckingFile,
            n => Self::Unknown(n),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Idle => "idle".into(),
            Self::Printing => "printing".into(),
            Self::FileTransferring => "receiving a file".into(),
            Self::ExposureTesting => "exposure test".into(),
            Self::DevicesTesting => "self-test".into(),
            Self::CheckingFile => "checking a file".into(),
            Self::Unknown(n) => format!("unknown state {n}"),
        }
    }
}

/// `Status.PrintInfo.Status`: stage of the current (or last) print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintState {
    Idle,
    Homing,
    Dropping,
    Exposing,
    Lifting,
    Pausing,
    Paused,
    Stopping,
    Stopped,
    Complete,
    FileChecking,
    Unknown(i64),
}

impl PrintState {
    pub fn from_code(code: i64) -> Self {
        match code {
            0 => Self::Idle,
            1 => Self::Homing,
            2 => Self::Dropping,
            3 => Self::Exposing,
            4 => Self::Lifting,
            5 => Self::Pausing,
            6 => Self::Paused,
            7 => Self::Stopping,
            8 => Self::Stopped,
            9 => Self::Complete,
            10 => Self::FileChecking,
            n => Self::Unknown(n),
        }
    }

    /// True while a job is running or paused. Unknown codes count as active
    /// so an unfamiliar state never looks idle.
    pub fn is_active(self) -> bool {
        !matches!(
            self,
            Self::Idle | Self::Stopped | Self::Complete | Self::Stopping
        )
    }

    pub fn label(self) -> String {
        match self {
            Self::Idle => "idle".into(),
            Self::Homing => "homing".into(),
            Self::Dropping => "lowering".into(),
            Self::Exposing => "exposing".into(),
            Self::Lifting => "lifting".into(),
            Self::Pausing => "pausing".into(),
            Self::Paused => "paused".into(),
            Self::Stopping => "stopping".into(),
            Self::Stopped => "stopped".into(),
            Self::Complete => "complete".into(),
            Self::FileChecking => "checking file".into(),
            Self::Unknown(n) => format!("unknown stage {n}"),
        }
    }
}

/// `Status.PrintInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintInfo {
    pub state: Option<PrintState>,
    pub current_layer: Option<i64>,
    pub total_layers: Option<i64>,
    /// Milliseconds per the spec.
    pub current_ticks: Option<i64>,
    pub total_ticks: Option<i64>,
    pub filename: Option<String>,
    /// 0 none, 1 MD5, 2 file IO, 3 resolution, 4 format, 5 model.
    pub error_number: Option<i64>,
    pub task_id: Option<String>,
    pub raw: Value,
}

impl PrintInfo {
    pub fn parse(raw: &Value) -> Self {
        Self {
            state: int(raw, "Status").map(PrintState::from_code),
            current_layer: int(raw, "CurrentLayer"),
            total_layers: int(raw, "TotalLayer"),
            current_ticks: int(raw, "CurrentTicks"),
            total_ticks: int(raw, "TotalTicks"),
            filename: text(raw, "Filename").filter(|s| !s.is_empty()),
            error_number: int(raw, "ErrorNumber"),
            task_id: text(raw, "TaskId").filter(|s| !s.is_empty()),
            raw: raw.clone(),
        }
    }

    /// Whole-percent progress by layer.
    pub fn progress_percent(&self) -> Option<u8> {
        let (cur, total) = (self.current_layer?, self.total_layers?);
        (total > 0).then(|| (cur.clamp(0, total) * 100 / total) as u8)
    }

    /// Estimated time left in milliseconds.
    pub fn remaining_ms(&self) -> Option<i64> {
        Some((self.total_ticks? - self.current_ticks?).max(0))
    }
}

/// A status report (`sdcp/status/...`).
#[derive(Debug, Clone, PartialEq)]
pub struct PrinterStatus {
    /// `CurrentStatus` codes; the first is the main one.
    pub current: Vec<MachineState>,
    pub previous: Option<i64>,
    pub uv_led_temp_c: Option<f64>,
    pub box_temp_c: Option<f64>,
    pub box_target_temp_c: Option<f64>,
    pub time_lapse_on: Option<bool>,
    pub print: Option<PrintInfo>,
    /// The `Status` object as received.
    pub raw: Value,
}

impl PrinterStatus {
    /// Parse a `Status` object.
    pub fn parse(raw: &Value) -> Self {
        let current = match raw.get("CurrentStatus") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .map(MachineState::from_code)
                .collect(),
            Some(_) => int(raw, "CurrentStatus")
                .map(MachineState::from_code)
                .into_iter()
                .collect(),
            None => Vec::new(),
        };
        Self {
            current,
            previous: int(raw, "PreviousStatus"),
            uv_led_temp_c: float(raw, "TempOfUVLED"),
            box_temp_c: float(raw, "TempOfBox"),
            box_target_temp_c: float(raw, "TempTargetBox"),
            time_lapse_on: int(raw, "TimeLapseStatus").map(|v| v != 0),
            print: raw.get("PrintInfo").map(PrintInfo::parse),
            raw: raw.clone(),
        }
    }

    /// Main machine state (first `CurrentStatus` entry; idle if absent).
    pub fn machine(&self) -> MachineState {
        self.current.first().copied().unwrap_or(MachineState::Idle)
    }

    /// True if a print is in progress or paused.
    pub fn is_printing(&self) -> bool {
        self.current.contains(&MachineState::Printing)
            || self
                .print
                .as_ref()
                .and_then(|p| p.state)
                .is_some_and(PrintState::is_active)
    }
}

/// Printer attributes (`sdcp/attributes/...`).
#[derive(Debug, Clone, PartialEq)]
pub struct Attributes {
    pub name: String,
    pub machine_name: String,
    pub brand_name: String,
    pub protocol_version: String,
    pub firmware_version: String,
    pub mainboard_ip: String,
    pub mainboard_id: String,
    /// e.g. "11520x5120".
    pub resolution: Option<String>,
    /// e.g. "218.88x123.12x220".
    pub xyz_size: Option<String>,
    pub remaining_memory: Option<i64>,
    pub camera_status: Option<i64>,
    pub max_video_streams: Option<i64>,
    /// Camera stream slots in use. Each belongs to the connection that
    /// turned the camera on and is freed when that client switches it off
    /// or disconnects (observed on the Saturn 4 Ultra, firmware V1.5.2).
    pub video_streams_connected: Option<i64>,
    pub supported_file_types: Vec<String>,
    pub capabilities: Vec<String>,
    /// The `Attributes` object as received.
    pub raw: Value,
}

impl Attributes {
    pub fn parse(raw: &Value) -> Self {
        let t = |k: &str| text(raw, k).unwrap_or_default();
        Self {
            name: t("Name"),
            machine_name: t("MachineName"),
            brand_name: t("BrandName"),
            protocol_version: t("ProtocolVersion"),
            firmware_version: t("FirmwareVersion"),
            mainboard_ip: t("MainboardIP"),
            mainboard_id: t("MainboardID"),
            resolution: text(raw, "Resolution"),
            xyz_size: text(raw, "XYZsize"),
            remaining_memory: int(raw, "RemainingMemory"),
            camera_status: int(raw, "CameraStatus"),
            max_video_streams: int(raw, "MaximumVideoStreamAllowed"),
            video_streams_connected: int(raw, "NumberOfVideoStreamConnected"),
            supported_file_types: strings(raw, "SupportFileType"),
            capabilities: strings(raw, "Capabilities"),
            raw: raw.clone(),
        }
    }
}

/// One entry of a file listing (Cmd 258).
#[derive(Debug, Clone, PartialEq)]
pub struct FileEntry {
    /// Path exactly as the printer reports it; pass it back unchanged.
    pub name: String,
    pub used_size: Option<i64>,
    pub total_size: Option<i64>,
    /// 0 internal, 1 USB.
    pub storage_type: Option<i64>,
    pub is_folder: bool,
    pub raw: Value,
}

impl FileEntry {
    pub fn parse(raw: &Value) -> Self {
        Self {
            name: text(raw, "name")
                .or_else(|| text(raw, "Name"))
                .unwrap_or_default(),
            used_size: int(raw, "usedSize"),
            total_size: int(raw, "totalSize"),
            storage_type: int(raw, "storageType"),
            is_folder: int(raw, "type") == Some(0),
            raw: raw.clone(),
        }
    }

    /// Last path component.
    pub fn file_name(&self) -> &str {
        self.name
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&self.name)
    }
}

/// Outcome of a finished task in the print history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Other,
    Completed,
    Failed,
    Stopped,
    Unknown(i64),
}

impl TaskStatus {
    pub fn from_code(code: i64) -> Self {
        match code {
            0 => Self::Other,
            1 => Self::Completed,
            2 => Self::Failed,
            3 => Self::Stopped,
            n => Self::Unknown(n),
        }
    }
}

/// One history record (Cmd 321).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryDetail {
    pub task_id: String,
    pub task_name: String,
    /// Seconds on the printer's own clock. On firmware V1.5.2 this is not
    /// Unix time (values are a few days' worth of seconds), so only the
    /// difference `end_time - begin_time` is meaningful.
    pub begin_time: Option<i64>,
    pub end_time: Option<i64>,
    pub status: Option<TaskStatus>,
    pub layers_printed: Option<i64>,
    pub md5: Option<String>,
    /// Thumbnail URL on the printer (an HTTP BMP on port 3030).
    pub thumbnail: Option<String>,
    /// Code from the spec's ErrorStatusReason table (0–34).
    pub error_reason: Option<i64>,
    pub raw: Value,
}

impl HistoryDetail {
    /// File name without the printer's storage path.
    pub fn file_name(&self) -> &str {
        self.task_name.rsplit('/').next().unwrap_or(&self.task_name)
    }

    pub fn parse(raw: &Value) -> Self {
        Self {
            task_id: text(raw, "TaskId").unwrap_or_default(),
            task_name: text(raw, "TaskName").unwrap_or_default(),
            begin_time: int(raw, "BeginTime"),
            end_time: int(raw, "EndTime"),
            status: int(raw, "TaskStatus").map(TaskStatus::from_code),
            layers_printed: int(raw, "AlreadyPrintLayer"),
            md5: text(raw, "MD5").filter(|s| !s.is_empty()),
            thumbnail: text(raw, "Thumbnail").filter(|s| !s.is_empty()),
            error_reason: int(raw, "ErrorStatusReason"),
            raw: raw.clone(),
        }
    }
}

/// Meaning of a non-zero `Ack` for start-print (Cmd 128).
pub fn start_print_ack_meaning(ack: i64) -> Option<&'static str> {
    Some(match ack {
        1 => "printer is busy",
        2 => "file not found",
        3 => "file MD5 check failed",
        4 => "file read failed",
        5 => "resolution does not match this printer",
        6 => "unknown file format",
        7 => "file is for a different printer model",
        _ => return None,
    })
}

/// Text for a history `ErrorStatusReason` code, as a hint only.
pub fn error_reason_hint(code: i64) -> Option<&'static str> {
    Some(match code {
        0 => "no error",
        3 => "resin level low",
        6 => "foreign object detected",
        8 => "model detached (release failed)",
        12 => "USB drive removed",
        22 => "model warping",
        25 => "camera error",
        _ => return None,
    })
}

/// `name`, or else the first of `stem-2.ext`, `stem-3.ext`… that `taken`
/// says is free: a file sent or saved never replaces one already there.
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_owned();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2u32..)
        .map(|k| format!("{stem}-{k}{ext}"))
        .find(|n| !taken(n))
        .expect("some free name")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_keeps_unknown_fields_and_tolerates_types() {
        let raw = json!({
            "CurrentStatus": [1], "PreviousStatus": "0", "TempOfUVLED": 38.5, "TempOfBox": 27,
            "TimeLapseStatus": 0, "NewFirmwareField": {"x": 1},
            "PrintInfo": {"Status": 3, "CurrentLayer": 412, "TotalLayer": 1630,
                          "CurrentTicks": 3120000, "TotalTicks": 12170000, "Filename": "a.goo",
                          "ErrorNumber": 0, "TaskId": "t1"}
        });
        let s = PrinterStatus::parse(&raw);
        assert_eq!(s.machine(), MachineState::Printing);
        assert_eq!(s.previous, Some(0));
        assert!(s.is_printing());
        let p = s.print.as_ref().unwrap();
        assert_eq!(p.progress_percent(), Some(25));
        assert_eq!(p.remaining_ms(), Some(9050000));
        assert_eq!(s.raw["NewFirmwareField"]["x"], 1);
    }

    #[test]
    fn odd_status_shapes_do_not_panic() {
        for raw in [
            json!({}),
            json!({"CurrentStatus": 8}),
            json!({"CurrentStatus": ["2", null, 99]}),
            json!({"PrintInfo": null}),
            json!({"PrintInfo": {"Status": 42, "TotalLayer": 0, "CurrentLayer": 5}}),
            json!("nonsense"),
        ] {
            let s = PrinterStatus::parse(&raw);
            let _ = s.machine().label();
            if let Some(p) = &s.print {
                assert_eq!(p.progress_percent(), None);
            }
        }
        assert_eq!(
            PrinterStatus::parse(&json!({"CurrentStatus": ["2", null, 99]})).current,
            [MachineState::FileTransferring, MachineState::Unknown(99)]
        );
        assert!(PrintState::Unknown(42).is_active());
    }

    #[test]
    fn discovery_reply_v1_and_v3() {
        let ip = "10.0.0.2".parse().unwrap();
        let v3 = json!({"Id": "abc", "Data": {"Name": "P", "MachineName": "Saturn 4 Ultra",
            "BrandName": "ELEGOO", "MainboardIP": "10.0.0.2", "MainboardID": "m1",
            "ProtocolVersion": "V3.0.0", "FirmwareVersion": "V1.0"}});
        let p = DiscoveredPrinter::from_sdcp_reply(ip, v3).unwrap();
        assert_eq!(p.protocol, Protocol::SdcpV3);
        assert_eq!((p.id.as_str(), p.mainboard_id.as_str()), ("abc", "m1"));
        let v1 = json!({"Id": "x", "Data": {"Attributes": {"Name": "Q", "MainboardID": "m2",
            "ProtocolVersion": "V1.0.0"}, "Status": {}}});
        let p = DiscoveredPrinter::from_sdcp_reply(ip, v1).unwrap();
        assert_eq!(p.protocol, Protocol::SdcpV1);
        assert_eq!(p.name, "Q");
        assert!(DiscoveredPrinter::from_sdcp_reply(ip, json!({"Data": {}})).is_none());
        assert!(DiscoveredPrinter::from_sdcp_reply(ip, json!([1, 2])).is_none());
    }

    #[test]
    fn file_entry_names() {
        let f = FileEntry::parse(&json!({"name": "/local/a b.goo", "type": 1, "usedSize": 5}));
        assert_eq!(f.file_name(), "a b.goo");
        assert!(!f.is_folder);
        assert!(FileEntry::parse(&json!({"name": "/local/dir", "type": 0})).is_folder);
    }
}
