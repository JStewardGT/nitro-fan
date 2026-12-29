use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use crate::config::Config;

pub const DEFAULT_SOCKET_PATH: &str = "/run/nitro-fan/daemon.sock";
pub const DEFAULT_CONFIG_PATH: &str = "/etc/nitro-fan/config.toml";
pub const MAX_FAN_RPM: u16 = 6122;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FanMode {
    #[default]
    Auto,
    Min,
    Max,
}

impl FanMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FanMode::Auto => "auto",
            FanMode::Min => "min",
            FanMode::Max => "max",
        }
    }

    pub fn label_es(self) -> &'static str {
        match self {
            FanMode::Auto => "Automático",
            FanMode::Min => "Mínimo",
            FanMode::Max => "Máximo",
        }
    }
}

impl fmt::Display for FanMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label_es())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub cpu_fan_rpm: u16,
    pub gpu_fan_rpm: u16,
    pub cpu_fan_target_pct: u8,
    pub gpu_fan_target_pct: u8,
    pub mode: FanMode,
    pub safety_override_active: bool,
    pub safety_reason: Option<String>,
    pub coolboost: bool,
    pub ec_connected: bool,
    pub timestamp_unix_ms: u64,
    #[serde(default)]
    pub cpu_history: Vec<Option<f32>>,
    #[serde(default)]
    pub gpu_history: Vec<Option<f32>>,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            cpu_temp_c: None,
            gpu_temp_c: None,
            cpu_fan_rpm: 0,
            gpu_fan_rpm: 0,
            cpu_fan_target_pct: 0,
            gpu_fan_target_pct: 0,
            mode: FanMode::Auto,
            safety_override_active: false,
            safety_reason: None,
            coolboost: false,
            ec_connected: false,
            timestamp_unix_ms: 0,
            cpu_history: Vec::new(),
            gpu_history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    GetStatus,
    SetMode { mode: FanMode },
    GetConfig,
    UpdateConfig { config: Config },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Status(TelemetrySnapshot),
    Config(Config),
    Ok { message: String },
    Error { message: String },
}

pub fn send_request(socket_path: &Path, req: &Request) -> io::Result<Response> {
    let mut stream = UnixStream::connect(socket_path)?;
    let timeout = Duration::from_millis(1500);
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let mut payload = serde_json::to_vec(req)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    payload.push(b'\n');
    stream.write_all(&payload)?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "daemon closed connection without responding",
        ));
    }

    serde_json::from_str::<Response>(line.trim())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
