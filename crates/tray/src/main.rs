mod icons;
mod notify;

use std::env;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use icons::{build_icon, IconKind};
use ksni::blocking::TrayMethods;
use ksni::menu::{RadioGroup, RadioItem, StandardItem};
use ksni::{Icon, MenuItem, ToolTip, Tray};
use nitro_fan_core::{
    send_request, FanMode, Request, Response, TelemetrySnapshot, DEFAULT_SOCKET_PATH,
};
use notify::Notifier;

struct NitroTray {
    socket_path: PathBuf,
    snapshot: TelemetrySnapshot,
    connected: bool,
    last_icon_kind: IconKind,
    cached_icon: Vec<Icon>,
}

impl NitroTray {
    fn new(socket_path: PathBuf) -> Self {
        let initial_kind = IconKind::Disconnected;
        Self {
            socket_path,
            snapshot: TelemetrySnapshot::default(),
            connected: false,
            last_icon_kind: initial_kind,
            cached_icon: build_icon(initial_kind),
        }
    }

    fn apply_snapshot(&mut self, connected: bool, snap: Option<TelemetrySnapshot>) -> bool {
        let mut changed = self.connected != connected;
        self.connected = connected;
        if let Some(s) = snap {
            if self.snapshot != s {
                self.snapshot = s;
                changed = true;
            }
        }
        let kind = IconKind::from_state(
            self.connected,
            self.snapshot.mode,
            self.snapshot.safety_override_active,
        );
        if kind != self.last_icon_kind {
            self.last_icon_kind = kind;
            self.cached_icon = build_icon(kind);
            changed = true;
        }
        changed
    }

    fn set_mode(&self, mode: FanMode) {
        let _ = send_request(&self.socket_path, &Request::SetMode { mode });
    }

    fn open_gui(&self) {
        let mut gui_bin = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("nitro-fan-gui")))
            .unwrap_or_else(|| PathBuf::from("/usr/local/bin/nitro-fan-gui"));

        if !gui_bin.exists() {
            gui_bin = PathBuf::from("/usr/local/bin/nitro-fan-gui");
        }
        let _ = Command::new(gui_bin)
            .arg("--socket")
            .arg(&self.socket_path)
            .spawn();
    }
}

impl Tray for NitroTray {
    fn id(&self) -> String {
        "nitro-fan-tray".to_string()
    }

    fn title(&self) -> String {
        "NitroFan".to_string()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.cached_icon.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        if !self.connected {
            return ToolTip {
                title: "NitroFan — Sin conexión".to_string(),
                description: "El servicio nitro-fan-daemon no está activo.".to_string(),
                ..Default::default()
            };
        }

        let title = if self.snapshot.safety_override_active {
            "NitroFan — ⚠ Protección Térmica".to_string()
        } else {
            format!("NitroFan — {}", self.snapshot.mode.label_es())
        };

        let cpu_t = self
            .snapshot
            .cpu_temp_c
            .map_or("N/A".to_string(), |t| format!("{t:.0}°C"));
        let gpu_t = self
            .snapshot
            .gpu_temp_c
            .map_or("N/A / Susp.".to_string(), |t| format!("{t:.0}°C"));

        let description = format!(
            "CPU: {} ({} RPM · {}%)\nGPU: {} ({} RPM · {}%)",
            cpu_t,
            self.snapshot.cpu_fan_rpm,
            self.snapshot.cpu_fan_target_pct,
            gpu_t,
            self.snapshot.gpu_fan_rpm,
            self.snapshot.gpu_fan_target_pct,
        );

        ToolTip {
            title,
            description,
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.open_gui();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let selected = match self.snapshot.mode {
            FanMode::Auto => 0,
            FanMode::Min => 1,
            FanMode::Max => 2,
        };

        vec![
            MenuItem::Standard(StandardItem {
                label: "Abrir Monitor".to_string(),
                activate: Box::new(|tray: &mut Self| tray.open_gui()),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::RadioGroup(RadioGroup {
                selected,
                select: Box::new(|tray: &mut Self, idx: usize| {
                    let mode = match idx {
                        0 => FanMode::Auto,
                        1 => FanMode::Min,
                        2 => FanMode::Max,
                        _ => FanMode::Auto,
                    };
                    tray.set_mode(mode);
                    tray.snapshot.mode = mode;
                    let kind = IconKind::from_state(
                        tray.connected,
                        mode,
                        tray.snapshot.safety_override_active,
                    );
                    if kind != tray.last_icon_kind {
                        tray.last_icon_kind = kind;
                        tray.cached_icon = build_icon(kind);
                    }
                }),
                options: vec![
                    RadioItem {
                        label: "Automático (Por defecto)".to_string(),
                        ..Default::default()
                    },
                    RadioItem {
                        label: "Mínimo (Silencioso 20%)".to_string(),
                        ..Default::default()
                    },
                    RadioItem {
                        label: "Máximo (Turbo 100%)".to_string(),
                        ..Default::default()
                    },
                ],
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: "Salir de la bandeja".to_string(),
                activate: Box::new(|_| {
                    std::process::exit(0);
                }),
                ..Default::default()
            }),
        ]
    }
}

fn parse_socket_arg() -> PathBuf {
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        if arg == "--socket" {
            if let Some(p) = it.next() {
                return PathBuf::from(p);
            }
        }
    }
    PathBuf::from(DEFAULT_SOCKET_PATH)
}

fn main() {
    let socket_path = parse_socket_arg();
    let tray = NitroTray::new(socket_path.clone());

    let handle = match tray.spawn() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("nitro-fan-tray: failed to start StatusNotifierItem: {e}");
            std::process::exit(1);
        }
    };

    let notify_handle = handle.clone();
    let mut notifier = Notifier::new(
        socket_path.clone(),
        Arc::new(move || {
            notify_handle.update(|tray: &mut NitroTray| {
                tray.snapshot.mode = FanMode::Auto;
                let kind = IconKind::from_state(
                    tray.connected,
                    FanMode::Auto,
                    tray.snapshot.safety_override_active,
                );
                if kind != tray.last_icon_kind {
                    tray.last_icon_kind = kind;
                    tray.cached_icon = build_icon(kind);
                }
            });
        }),
    );

    loop {
        match send_request(&socket_path, &Request::GetStatus) {
            Ok(Response::Status(snap)) => {
                notifier.update(
                    snap.mode,
                    snap.safety_override_active,
                    snap.cpu_temp_c,
                    snap.gpu_temp_c,
                    snap.safety_reason.as_deref(),
                );
                let mut needs_refresh = false;
                handle.update(|tray: &mut NitroTray| {
                    needs_refresh = tray.apply_snapshot(true, Some(snap));
                });
                let _ = needs_refresh;
            }
            _ => {
                handle.update(|tray: &mut NitroTray| {
                    tray.apply_snapshot(false, None);
                });
            }
        }
        thread::sleep(Duration::from_secs(2));
    }
}
