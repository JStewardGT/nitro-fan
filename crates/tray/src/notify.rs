use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use nitro_fan_core::{send_request, FanMode, Request};
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::Value;
use zbus::MatchRule;

const NOTIFY_COOLDOWN: Duration = Duration::from_secs(60);

pub struct Notifier {
    last_id: Arc<AtomicU32>,
    last_sent: Option<Instant>,
    was_active: bool,
}

impl Notifier {
    pub fn new(socket_path: PathBuf, on_switch_auto: Arc<dyn Fn() + Send + Sync>) -> Self {
        let last_id = Arc::new(AtomicU32::new(0));
        let listener_id = Arc::clone(&last_id);

        // Background thread listening for user clicking "Cambiar a Automático"
        thread::spawn(move || {
            let Ok(conn) = Connection::session() else {
                return;
            };
            let Ok(rule) = MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface("org.freedesktop.Notifications")
                .and_then(|b| b.member("ActionInvoked"))
                .map(|b| b.build())
            else {
                return;
            };

            let Ok(iter) = MessageIterator::for_match_rule(rule, &conn, Some(8)) else {
                return;
            };

            for msg in iter.flatten() {
                if let Ok((id, action_key)) = msg.body().deserialize::<(u32, String)>() {
                    let expected = listener_id.load(Ordering::Relaxed);
                    if expected != 0 && id == expected && action_key == "switch_auto" {
                        let _ = send_request(&socket_path, &Request::SetMode { mode: FanMode::Auto });
                        on_switch_auto();
                    }
                }
            }
        });

        Self {
            last_id,
            last_sent: None,
            was_active: false,
        }
    }

    pub fn update(
        &mut self,
        mode: FanMode,
        safety_active: bool,
        cpu_temp: Option<f32>,
        gpu_temp: Option<f32>,
        reason: Option<&str>,
    ) {
        let should_consider = mode == FanMode::Min && safety_active;
        if !should_consider {
            self.was_active = false;
            return;
        }

        let cooldown_elapsed = self
            .last_sent
            .is_none_or(|t| t.elapsed() >= NOTIFY_COOLDOWN);

        if !self.was_active || cooldown_elapsed {
            self.was_active = true;
            self.last_sent = Some(Instant::now());

            let cpu_s = cpu_temp.map_or("N/A".to_string(), |t| format!("{t:.0}°C"));
            let gpu_s = gpu_temp.map_or("N/A".to_string(), |t| format!("{t:.0}°C"));
            let detail = reason.unwrap_or("temperatura crítica alcanzada");
            let body = format!(
                "CPU {cpu_s} / GPU {gpu_s} ({detail}). Se activó la protección térmica. ¿Cambiar a modo Automático?"
            );

            let prev_id = self.last_id.load(Ordering::Relaxed);
            if let Some(new_id) = send_kde_notification(prev_id, &body) {
                self.last_id.store(new_id, Ordering::Relaxed);
            }
        }
    }
}

fn send_kde_notification(replaces_id: u32, body: &str) -> Option<u32> {
    let conn = Connection::session().ok()?;
    let actions: Vec<&str> = vec!["switch_auto", "Cambiar a Automático"];
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("urgency", Value::U8(2)); // Critical urgency

    let reply = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "NitroFan",
                replaces_id,
                "dialog-warning",
                "Temperatura alta en modo Mínimo",
                body,
                actions,
                hints,
                15_000_i32,
            ),
        )
        .ok()?;

    reply.body().deserialize::<u32>().ok()
}
