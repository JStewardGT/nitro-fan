mod ec;
mod ipc;
mod sensors;

use std::collections::VecDeque;
use std::env;
use std::fs;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ec::{DevPortEc, EmbeddedController, MockEc};
use nitro_fan_core::{
    Config, FanControllerState, FanMode, Request, Response, TelemetrySnapshot,
    DEFAULT_CONFIG_PATH, DEFAULT_SOCKET_PATH,
};
use sensors::{CpuSensor, GpuSensor};

struct Args {
    dry_run: bool,
    reset_ec: bool,
    socket_path: PathBuf,
    config_path: PathBuf,
}

fn parse_args() -> Args {
    let mut args = Args {
        dry_run: false,
        reset_ec: false,
        socket_path: PathBuf::from(DEFAULT_SOCKET_PATH),
        config_path: PathBuf::from(DEFAULT_CONFIG_PATH),
    };

    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--dry-run" => args.dry_run = true,
            "--reset-ec" => args.reset_ec = true,
            "--socket" => {
                if let Some(p) = it.next() {
                    args.socket_path = PathBuf::from(p);
                }
            }
            "--config" => {
                if let Some(p) = it.next() {
                    args.config_path = PathBuf::from(p);
                }
            }
            "--help" | "-h" => {
                eprintln!(
                    "Usage: nitro-fan-daemon [--dry-run] [--reset-ec] [--socket PATH] [--config PATH]"
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("nitro-fan-daemon: unknown argument '{other}'");
                std::process::exit(2);
            }
        }
    }
    args
}

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn main() {
    let args = parse_args();

    if args.reset_ec {
        match DevPortEc::reset_once() {
            Ok(()) => {
                eprintln!("nitro-fan-daemon: EC reset to BIOS Auto completed");
                return;
            }
            Err(e) => {
                eprintln!("nitro-fan-daemon: failed to reset EC: {e}");
                std::process::exit(1);
            }
        }
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        if let Err(e) = signal_hook::flag::register(sig, Arc::clone(&shutdown)) {
            eprintln!("nitro-fan-daemon: failed to register signal {sig}: {e}");
        }
    }

    let mut config = Config::load_or_default(&args.config_path);
    let mut ec: Box<dyn EmbeddedController> = if args.dry_run {
        eprintln!("nitro-fan-daemon: starting in --dry-run mode (MockEC)");
        Box::new(MockEc::new())
    } else {
        match DevPortEc::open() {
            Ok(dev) => Box::new(dev),
            Err(e) => {
                eprintln!("nitro-fan-daemon: cannot open /dev/port: {e}");
                std::process::exit(1);
            }
        }
    };

    if let Err(e) = ec.init_manual_mode() {
        eprintln!("nitro-fan-daemon: failed to initialize EC manual mode: {e}");
        std::process::exit(1);
    }

    let listener = match ipc::bind_socket(&args.socket_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!(
                "nitro-fan-daemon: failed to bind socket {}: {e}",
                args.socket_path.display()
            );
            let _ = ec.reset_to_bios_auto();
            std::process::exit(1);
        }
    };

    eprintln!(
        "nitro-fan-daemon: listening on {} (mode=Auto, poll={}ms)",
        args.socket_path.display(),
        config.poll_interval_ms
    );

    let mut cpu_sensor = CpuSensor::new();
    let mut gpu_sensor = GpuSensor::new();
    let mut controller = FanControllerState::new();
    let mut mode = FanMode::Auto;
    let mut snapshot = TelemetrySnapshot::default();
    const MAX_HISTORY: usize = 60;
    let mut cpu_history: VecDeque<Option<f32>> = VecDeque::with_capacity(MAX_HISTORY);
    let mut gpu_history: VecDeque<Option<f32>> = VecDeque::with_capacity(MAX_HISTORY);

    let mut last_tick = Instant::now();
    let mut last_wall = SystemTime::now();
    let mut force_update = true;

    while !shutdown.load(Ordering::Relaxed) {
        let now_wall = SystemTime::now();
        let now_inst = Instant::now();
        let poll_interval = Duration::from_millis(config.poll_interval_ms);

        // Detect suspend/resume via wall-clock jump vs monotonic elapsed
        let wall_jump = now_wall
            .duration_since(last_wall)
            .unwrap_or_default();
        let mono_elapsed = now_inst.duration_since(last_tick);
        if wall_jump > mono_elapsed + Duration::from_secs(5) {
            eprintln!("nitro-fan-daemon: resume from suspend detected, re-initializing EC manual mode");
            if let Err(e) = ec.init_manual_mode() {
                eprintln!("nitro-fan-daemon: EC re-init error after resume: {e}");
            }
            controller.reset_steps();
            force_update = true;
        }

        if force_update || mono_elapsed >= poll_interval {
            force_update = false;
            last_tick = now_inst;
            last_wall = now_wall;

            let cpu_temp = cpu_sensor.read_temp_c();
            let gpu_temp = gpu_sensor.read_temp_c();
            let decision = controller.evaluate(mode, cpu_temp, gpu_temp, &config);

            let ec_connected = match ec.apply_fans(decision.cpu_pct, decision.gpu_pct, decision.coolboost) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("nitro-fan-daemon: EC write error: {e}");
                    false
                }
            };

            let cpu_rpm = ec.read_cpu_rpm().unwrap_or(0);
            let gpu_rpm = ec.read_gpu_rpm().unwrap_or(0);

            if cpu_history.len() >= MAX_HISTORY {
                cpu_history.pop_front();
            }
            if gpu_history.len() >= MAX_HISTORY {
                gpu_history.pop_front();
            }
            cpu_history.push_back(cpu_temp);
            gpu_history.push_back(gpu_temp);

            snapshot = TelemetrySnapshot {
                cpu_temp_c: cpu_temp,
                gpu_temp_c: gpu_temp,
                cpu_fan_rpm: cpu_rpm,
                gpu_fan_rpm: gpu_rpm,
                cpu_fan_target_pct: decision.cpu_pct,
                gpu_fan_target_pct: decision.gpu_pct,
                mode,
                safety_override_active: decision.safety_override_active,
                safety_reason: decision.safety_reason,
                coolboost: decision.coolboost,
                ec_connected,
                timestamp_unix_ms: unix_ms_now(),
                cpu_history: cpu_history.iter().copied().collect(),
                gpu_history: gpu_history.iter().copied().collect(),
            };
        }

        let remaining = poll_interval.saturating_sub(Instant::now().duration_since(last_tick));
        let timeout_ms = remaining.as_millis().clamp(1, 2000) as libc::c_int;

        let mut pfd = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };

        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
            while let Ok((stream, _)) = listener.accept() {
                ipc::handle_client(stream, |req| match req {
                    Request::GetStatus => Response::Status(snapshot.clone()),
                    Request::SetMode { mode: new_mode } => {
                        mode = new_mode;
                        controller.reset_steps();
                        force_update = true;
                        eprintln!("nitro-fan-daemon: mode changed to {}", mode.label_es());
                        Response::Ok {
                            message: format!("Modo cambiado a {}", mode.label_es()),
                        }
                    }
                    Request::GetConfig => Response::Config(config.clone()),
                    Request::UpdateConfig {
                        config: mut new_cfg,
                    } => {
                        new_cfg.sanitize();
                        config = new_cfg;
                        if let Err(e) = config.save(&args.config_path) {
                            eprintln!(
                                "nitro-fan-daemon: warning: could not persist config to {}: {e}",
                                args.config_path.display()
                            );
                        }
                        controller.reset_steps();
                        force_update = true;
                        Response::Ok {
                            message: "Configuración actualizada".to_string(),
                        }
                    }
                });
            }
        }
    }

    eprintln!("nitro-fan-daemon: shutting down cleanly");
    let _ = ec.reset_to_bios_auto();
    drop(listener);
    let _ = fs::remove_file(&args.socket_path);
}
