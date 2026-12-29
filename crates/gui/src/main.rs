mod chart;

use std::collections::VecDeque;
use std::env;
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::time::Duration;

use chart::{TempChart, COLOR_CPU, COLOR_GPU, HISTORY_LEN};
use iced::widget::{
    button, canvas, column, container, progress_bar, row, slider, text, Space,
};
use iced::{
    time, window, Alignment, Background, Border, Color, Element, Length, Size, Subscription, Task,
    Theme,
};
use nitro_fan_core::{
    send_request, Config, FanMode, Request, Response, TelemetrySnapshot, DEFAULT_SOCKET_PATH,
    MAX_FAN_RPM,
};

struct InstanceLock(#[allow(dead_code)] File);

fn acquire_single_instance_lock() -> Option<InstanceLock> {
    let dir = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    let path = PathBuf::from(dir).join("nitro-fan-gui.lock");
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
        .ok()?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Some(InstanceLock(file))
    } else {
        None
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

#[derive(Debug, Clone)]
enum Message {
    Tick,
    SetMode(FanMode),
    ToggleSettings,
    MinDutyChanged(u8),
    SaveConfig,
    ResetCurve,
}

struct NitroGui {
    socket_path: PathBuf,
    snapshot: TelemetrySnapshot,
    config: Config,
    connected: bool,
    cpu_history: VecDeque<Option<f32>>,
    gpu_history: VecDeque<Option<f32>>,
    show_settings: bool,
    status_note: Option<String>,
}

impl NitroGui {
    fn new(socket_path: PathBuf) -> (Self, Task<Message>) {
        let mut gui = Self {
            socket_path,
            snapshot: TelemetrySnapshot::default(),
            config: Config::default(),
            connected: false,
            cpu_history: VecDeque::with_capacity(HISTORY_LEN),
            gpu_history: VecDeque::with_capacity(HISTORY_LEN),
            show_settings: false,
            status_note: None,
        };
        gui.fetch_config();
        gui.poll_status();
        (gui, Task::none())
    }

    fn fetch_config(&mut self) {
        if let Ok(Response::Config(cfg)) = send_request(&self.socket_path, &Request::GetConfig) {
            self.config = cfg;
        }
    }

    fn poll_status(&mut self) {
        match send_request(&self.socket_path, &Request::GetStatus) {
            Ok(Response::Status(snap)) => {
                self.connected = true;
                if !snap.cpu_history.is_empty() || !snap.gpu_history.is_empty() {
                    self.cpu_history.clear();
                    self.gpu_history.clear();
                    for &v in snap.cpu_history.iter().rev().take(HISTORY_LEN).rev() {
                        self.cpu_history.push_back(v);
                    }
                    for &v in snap.gpu_history.iter().rev().take(HISTORY_LEN).rev() {
                        self.gpu_history.push_back(v);
                    }
                } else {
                    if self.cpu_history.len() >= HISTORY_LEN {
                        self.cpu_history.pop_front();
                    }
                    if self.gpu_history.len() >= HISTORY_LEN {
                        self.gpu_history.pop_front();
                    }
                    self.cpu_history.push_back(snap.cpu_temp_c);
                    self.gpu_history.push_back(snap.gpu_temp_c);
                }
                self.snapshot = snap;
            }
            _ => {
                self.connected = false;
            }
        }
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Tick => {
                self.poll_status();
            }
            Message::SetMode(mode) => {
                match send_request(&self.socket_path, &Request::SetMode { mode }) {
                    Ok(Response::Ok { .. }) => {
                        self.snapshot.mode = mode;
                        self.status_note = Some(format!("Modo: {}", mode.label_es()));
                        self.poll_status();
                    }
                    Ok(Response::Error { message }) => {
                        self.status_note = Some(format!("Error: {message}"));
                    }
                    _ => {
                        self.connected = false;
                        self.status_note = Some("No se pudo conectar al daemon".to_string());
                    }
                }
            }
            Message::ToggleSettings => {
                self.show_settings = !self.show_settings;
                if self.show_settings {
                    self.fetch_config();
                }
            }
            Message::MinDutyChanged(val) => {
                self.config.min_mode_duty_pct = val;
            }
            Message::SaveConfig => {
                let req = Request::UpdateConfig {
                    config: self.config.clone(),
                };
                match send_request(&self.socket_path, &req) {
                    Ok(Response::Ok { message }) => {
                        self.status_note = Some(message);
                    }
                    _ => {
                        self.status_note = Some("Error guardando configuración".to_string());
                    }
                }
            }
            Message::ResetCurve => {
                let defaults = Config::default();
                self.config.min_mode_duty_pct = defaults.min_mode_duty_pct;
                self.config.cpu_curve = defaults.cpu_curve;
                self.config.gpu_curve = defaults.gpu_curve;
                let _ = send_request(
                    &self.socket_path,
                    &Request::UpdateConfig {
                        config: self.config.clone(),
                    },
                );
                self.status_note = Some("Curva restaurada por defecto".to_string());
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        time::every(Duration::from_millis(1000)).map(|_| Message::Tick)
    }

    fn view(&self) -> Element<'_, Message> {
        let dot_color = if self.connected {
            Color::from_rgb(0.0, 0.82, 0.63)
        } else {
            Color::from_rgb(0.95, 0.30, 0.25)
        };
        let conn_label = if self.connected {
            "Conectado"
        } else {
            "Sin daemon"
        };

        // Header
        let header = row![
            column![
                text("NITRO FAN").size(20).color(Color::from_rgb(0.95, 0.96, 0.98)),
                text("Acer Nitro AN515-52 - Control térmico")
                    .size(11)
                    .color(Color::from_rgb(0.56, 0.60, 0.68)),
            ]
            .spacing(2),
            Space::new().width(Length::Fill),
            container(
                row![
                    status_dot(dot_color),
                    text(conn_label).size(11).color(Color::from_rgb(0.82, 0.85, 0.90)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            )
            .padding([5, 10])
            .style(pill_style(Color::from_rgb(0.11, 0.13, 0.17))),
        ]
        .align_y(Alignment::Center);

        let mut content = column![header].spacing(12);

        // Safety alert banner
        if self.snapshot.safety_override_active {
            let reason = self
                .snapshot
                .safety_reason
                .as_deref()
                .unwrap_or("Temperatura crítica");
            let banner = container(
                row![
                    container(text("!").size(12).color(Color::from_rgb(0.08, 0.08, 0.10)))
                        .padding([2, 7])
                        .style(pill_style(Color::from_rgb(1.0, 0.72, 0.18))),
                    Space::new().width(8),
                    column![
                        text("Protección Térmica Activa")
                            .size(13)
                            .color(Color::from_rgb(1.0, 0.80, 0.30)),
                        text(reason)
                            .size(11)
                            .color(Color::from_rgb(0.92, 0.88, 0.80)),
                    ]
                    .spacing(2),
                    Space::new().width(Length::Fill),
                    button(text("Pasar a Automático").size(12))
                        .padding([6, 12])
                        .style(mode_btn_style(true, Color::from_rgb(0.0, 0.72, 0.55)))
                        .on_press(Message::SetMode(FanMode::Auto)),
                ]
                .align_y(Alignment::Center),
            )
            .padding(10)
            .style(card_style(
                Color::from_rgba(0.95, 0.55, 0.10, 0.16),
                Color::from_rgb(0.95, 0.65, 0.15),
            ));
            content = content.push(banner);
        }

        // Sensor cards
        let cpu_card = sensor_card(
            "CPU",
            "Intel CoffeeLake-H",
            self.snapshot.cpu_temp_c,
            self.snapshot.cpu_fan_rpm,
            self.snapshot.cpu_fan_target_pct,
            COLOR_CPU,
        );
        let gpu_card = sensor_card(
            "GPU",
            "NVIDIA GTX 1050",
            self.snapshot.gpu_temp_c,
            self.snapshot.gpu_fan_rpm,
            self.snapshot.gpu_fan_target_pct,
            COLOR_GPU,
        );
        content = content.push(row![cpu_card, gpu_card].spacing(12));

        // Live Chart
        let chart_header = row![
            text("Historial (60 s)")
                .size(11)
                .color(Color::from_rgb(0.65, 0.69, 0.76)),
            Space::new().width(Length::Fill),
            row![
                color_swatch(COLOR_CPU),
                text("CPU").size(11).color(COLOR_CPU),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            Space::new().width(12),
            row![
                color_swatch(COLOR_GPU),
                text("GPU").size(11).color(COLOR_GPU),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        ]
        .align_y(Alignment::Center);

        let chart_widget = canvas(TempChart {
            cpu_history: &self.cpu_history,
            gpu_history: &self.gpu_history,
            critical_temp_c: self.config.cpu_critical_temp_c,
        })
        .width(Length::Fill)
        .height(115);

        content = content.push(column![chart_header, chart_widget].spacing(4));

        // Mode buttons
        let min_label = format!("Mínimo ({}%)", self.config.min_mode_duty_pct);
        let mode_row = row![
            mode_button(
                min_label,
                "Silencioso",
                self.snapshot.mode == FanMode::Min,
                Color::from_rgb(0.30, 0.65, 1.0),
                FanMode::Min,
            ),
            mode_button(
                "Automático".to_string(),
                "Por defecto",
                self.snapshot.mode == FanMode::Auto,
                Color::from_rgb(0.0, 0.78, 0.60),
                FanMode::Auto,
            ),
            mode_button(
                "Máximo".to_string(),
                "Turbo 100%",
                self.snapshot.mode == FanMode::Max,
                Color::from_rgb(1.0, 0.25, 0.20),
                FanMode::Max,
            ),
        ]
        .spacing(10);
        content = content.push(mode_row);

        // Footer row: settings toggle + status note
        let toggle_text = if self.show_settings {
            "[-] Ocultar configuración"
        } else {
            "[+] Configuración / Curva"
        };
        let mut footer = row![
            button(text(toggle_text).size(11).color(Color::from_rgb(0.75, 0.79, 0.86)))
                .padding([4, 8])
                .style(subtle_btn_style())
                .on_press(Message::ToggleSettings),
            Space::new().width(Length::Fill),
        ]
        .align_y(Alignment::Center);

        if let Some(note) = &self.status_note {
            footer = footer.push(
                text(note)
                    .size(11)
                    .color(Color::from_rgb(0.56, 0.62, 0.70)),
            );
        }
        content = content.push(footer);

        // Collapsible settings
        if self.show_settings {
            let curve_parts: Vec<String> = self
                .config
                .cpu_curve
                .iter()
                .map(|pt| {
                    format!(
                        "{:.0}°C/{:.0}°C: {}%",
                        pt.up_temp_c, pt.down_temp_c, pt.fan_pct
                    )
                })
                .collect();
            let curve_lines = format!("Curva Auto (sube/baja): {}", curve_parts.join("  |  "));
            let settings_box = container(
                column![
                    row![
                        text(format!(
                            "Velocidad base en modo Mínimo: {}%",
                            self.config.min_mode_duty_pct
                        ))
                        .size(12)
                        .color(Color::from_rgb(0.88, 0.90, 0.94)),
                        Space::new().width(Length::Fill),
                        text(format!(
                            "Alerta: CPU >= {:.0}°C | GPU >= {:.0}°C",
                            self.config.cpu_critical_temp_c, self.config.gpu_critical_temp_c
                        ))
                        .size(10)
                        .color(Color::from_rgb(0.62, 0.66, 0.72)),
                    ]
                    .align_y(Alignment::Center),
                    slider(10..=50, self.config.min_mode_duty_pct, Message::MinDutyChanged),
                    text(curve_lines)
                        .size(10)
                        .color(Color::from_rgb(0.60, 0.66, 0.74)),
                    row![
                        button(text("Restaurar curva").size(11))
                            .padding([5, 10])
                            .style(subtle_btn_style())
                            .on_press(Message::ResetCurve),
                        Space::new().width(Length::Fill),
                        button(text("Guardar").size(11))
                            .padding([5, 14])
                            .style(mode_btn_style(true, Color::from_rgb(0.0, 0.72, 0.55)))
                            .on_press(Message::SaveConfig),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(8),
            )
            .padding(10)
            .style(card_style(
                Color::from_rgb(0.09, 0.10, 0.14),
                Color::from_rgba(1.0, 1.0, 1.0, 0.08),
            ));
            content = content.push(settings_box);
        }

        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(16)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.055, 0.062, 0.082))),
                ..Default::default()
            })
            .into()
    }
}

fn temp_color(temp: Option<f32>, fallback: Color) -> Color {
    match temp {
        Some(t) if t >= 82.0 => Color::from_rgb(1.0, 0.25, 0.20),
        Some(t) if t >= 68.0 => Color::from_rgb(1.0, 0.70, 0.15),
        Some(_) => fallback,
        None => Color::from_rgb(0.50, 0.54, 0.60),
    }
}

fn sensor_card<'a>(
    title: &'a str,
    subtitle: &'a str,
    temp: Option<f32>,
    rpm: u16,
    target_pct: u8,
    accent: Color,
) -> Element<'a, Message> {
    let temp_str = temp.map_or("N/A".to_string(), |t| format!("{t:.1} °C"));
    let tcolor = temp_color(temp, accent);
    let rpm_ratio = (rpm as f32 / MAX_FAN_RPM as f32).clamp(0.0, 1.0) * 100.0;
    let bar_val = if rpm > 0 { rpm_ratio } else { target_pct as f32 };

    container(
        column![
            row![
                text(title).size(13).color(accent),
                Space::new().width(Length::Fill),
                text(subtitle)
                    .size(10)
                    .color(Color::from_rgb(0.55, 0.59, 0.67)),
            ]
            .align_y(Alignment::Center),
            text(temp_str).size(28).color(tcolor),
            progress_bar(0.0..=100.0, bar_val).girth(6),
            row![
                text(format!("{rpm} RPM"))
                    .size(11)
                    .color(Color::from_rgb(0.84, 0.87, 0.92)),
                Space::new().width(Length::Fill),
                text(format!("Objetivo: {target_pct}%"))
                    .size(11)
                    .color(Color::from_rgb(0.60, 0.64, 0.72)),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .padding(12)
    .style(card_style(
        Color::from_rgb(0.085, 0.095, 0.125),
        Color::from_rgba(1.0, 1.0, 1.0, 0.08),
    ))
    .into()
}

fn mode_button<'a>(
    label: String,
    sublabel: &'a str,
    active: bool,
    accent: Color,
    mode: FanMode,
) -> Element<'a, Message> {
    let text_color = if active {
        Color::from_rgb(0.05, 0.06, 0.08)
    } else {
        Color::from_rgb(0.88, 0.90, 0.94)
    };
    let sub_color = if active {
        Color::from_rgba(0.05, 0.06, 0.08, 0.75)
    } else {
        Color::from_rgb(0.56, 0.60, 0.68)
    };

    button(
        column![
            text(label).size(13).color(text_color),
            text(sublabel).size(10).color(sub_color),
        ]
        .align_x(Alignment::Center)
        .spacing(1),
    )
    .width(Length::Fill)
    .padding([8, 10])
    .style(mode_btn_style(active, accent))
    .on_press(Message::SetMode(mode))
    .into()
}

fn card_style(bg: Color, border_color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    }
}

fn pill_style(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
            width: 1.0,
            radius: 20.0.into(),
        },
        ..Default::default()
    }
}

fn mode_btn_style(
    active: bool,
    accent: Color,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = if active {
            accent
        } else if matches!(status, button::Status::Hovered) {
            Color::from_rgb(0.14, 0.16, 0.21)
        } else {
            Color::from_rgb(0.095, 0.105, 0.14)
        };
        let border_color = if active {
            accent
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.10)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        }
    }
}

fn subtle_btn_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let bg = if matches!(status, button::Status::Hovered) {
            Color::from_rgb(0.14, 0.16, 0.21)
        } else {
            Color::from_rgb(0.095, 0.105, 0.14)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::from_rgb(0.84, 0.87, 0.92),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        }
    }
}

fn status_dot<'a>(color: Color) -> Element<'a, Message> {
    container(Space::new().width(8).height(8))
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: 4.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

fn color_swatch<'a>(color: Color) -> Element<'a, Message> {
    container(Space::new().width(9).height(9))
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: 2.5.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

fn build_window_icon() -> Option<window::Icon> {
    const SIZE: usize = 32;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let center = (SIZE as f32 - 1.0) / 2.0;
    let (cr, cg, cb) = (0x00u8, 0xD2u8, 0xA0u8);

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let angle = dy.atan2(dx);

            let mut alpha: f32 = 0.0;
            let (mut r, mut g, mut b) = (cr, cg, cb);

            if (12.2..=15.0).contains(&dist) {
                let edge = ((dist - 12.2).min(15.0 - dist) * 1.5).clamp(0.0, 1.0);
                alpha = alpha.max(edge);
            }
            if dist < 12.3 {
                alpha = alpha.max(0.92);
                r = 0x14;
                g = 0x17;
                b = 0x1F;
            }
            if (2.5..=10.8).contains(&dist) {
                let twist = dist * 0.11;
                let lobe = ((angle - twist) * 4.0).sin();
                if lobe > 0.25 {
                    let blade_a = ((lobe - 0.25) * 2.2).clamp(0.0, 1.0);
                    alpha = alpha.max(blade_a);
                    r = ((r as f32) * (1.0 - blade_a) + (cr as f32) * blade_a) as u8;
                    g = ((g as f32) * (1.0 - blade_a) + (cg as f32) * blade_a) as u8;
                    b = ((b as f32) * (1.0 - blade_a) + (cb as f32) * blade_a) as u8;
                }
            }
            if dist <= 3.2 {
                alpha = 1.0;
                r = cr;
                g = cg;
                b = cb;
            }

            let idx = (y * SIZE + x) * 4;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }

    window::icon::from_rgba(rgba, SIZE as u32, SIZE as u32).ok()
}

fn main() -> iced::Result {
    let _lock = match acquire_single_instance_lock() {
        Some(l) => l,
        None => {
            // Another instance is already open
            return Ok(());
        }
    };

    let socket_path = parse_socket_arg();

    iced::application(
        move || NitroGui::new(socket_path.clone()),
        NitroGui::update,
        NitroGui::view,
    )
    .title("NitroFan — Acer Nitro AN515-52")
    .subscription(NitroGui::subscription)
    .theme(|_: &NitroGui| Theme::Dark)
    .window(window::Settings {
        size: Size::new(540.0, 440.0),
        resizable: true,
        icon: build_window_icon(),
        ..Default::default()
    })
    .run()
}
