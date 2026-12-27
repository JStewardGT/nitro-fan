use crate::config::{Config, CurvePoint};
use crate::protocol::FanMode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanDecision {
    pub cpu_pct: u8,
    pub gpu_pct: u8,
    pub coolboost: bool,
    pub safety_override_active: bool,
    pub safety_reason: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct FanControllerState {
    cpu_step: Option<usize>,
    gpu_step: Option<usize>,
    safety_override_active: bool,
    safety_reason: Option<String>,
}

impl FanControllerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset_steps(&mut self) {
        self.cpu_step = None;
        self.gpu_step = None;
    }

    pub fn evaluate(
        &mut self,
        mode: FanMode,
        cpu_temp: Option<f32>,
        gpu_temp: Option<f32>,
        config: &Config,
    ) -> FanDecision {
        let cpu_auto = match cpu_temp {
            Some(t) => eval_curve(&mut self.cpu_step, t, &config.cpu_curve),
            None => 60, // Fail-safe when CPU sensor cannot be read
        };
        let gpu_auto = match gpu_temp {
            Some(t) => eval_curve(&mut self.gpu_step, t, &config.gpu_curve),
            None => 0, // dGPU may be runtime-suspended
        };

        // Update thermal safety override state (latch with hysteresis)
        let cpu_hit = cpu_temp.filter(|&t| t >= config.cpu_critical_temp_c);
        let gpu_hit = gpu_temp.filter(|&t| t >= config.gpu_critical_temp_c);

        if cpu_hit.is_some() || gpu_hit.is_some() {
            self.safety_override_active = true;
            let mut parts = Vec::new();
            if let Some(t) = cpu_hit {
                parts.push(format!("CPU {:.0}°C >= {:.0}°C", t, config.cpu_critical_temp_c));
            }
            if let Some(t) = gpu_hit {
                parts.push(format!("GPU {:.0}°C >= {:.0}°C", t, config.gpu_critical_temp_c));
            }
            self.safety_reason = Some(parts.join(" | "));
        } else if self.safety_override_active {
            let cpu_safe = cpu_temp.is_none_or(|t| t <= config.safety_release_temp_c);
            let gpu_safe = gpu_temp.is_none_or(|t| t <= config.safety_release_temp_c);
            if cpu_safe && gpu_safe {
                self.safety_override_active = false;
                self.safety_reason = None;
            }
        }

        let (mut cpu_pct, mut gpu_pct, mut coolboost) = match mode {
            FanMode::Auto => {
                let mut c = cpu_auto;
                let mut g = gpu_auto;
                // Shared heatpipe cross-cooling
                if cpu_temp.is_some_and(|t| t >= config.cross_cool_trigger_c) {
                    g = g.max(config.cross_cool_floor_pct);
                }
                if gpu_temp.is_some_and(|t| t >= config.cross_cool_trigger_c) {
                    c = c.max(config.cross_cool_floor_pct);
                }
                (c, g, cpu_temp.is_some_and(|t| t >= 80.0) || gpu_temp.is_some_and(|t| t >= 78.0))
            }
            FanMode::Min => (config.min_mode_duty_pct, config.min_mode_duty_pct, false),
            FanMode::Max => (100, 100, true),
        };

        if self.safety_override_active {
            let extreme = cpu_temp.is_some_and(|t| t >= config.cpu_critical_temp_c + 3.0)
                || gpu_temp.is_some_and(|t| t >= config.gpu_critical_temp_c + 3.0);
            let floor = if extreme { 100 } else { 85 };
            cpu_pct = cpu_pct.max(cpu_auto).max(floor);
            gpu_pct = gpu_pct.max(gpu_auto).max(floor);
            coolboost = true;
        }

        FanDecision {
            cpu_pct: cpu_pct.min(100),
            gpu_pct: gpu_pct.min(100),
            coolboost,
            safety_override_active: self.safety_override_active,
            safety_reason: self.safety_reason.clone(),
        }
    }
}

fn eval_curve(step: &mut Option<usize>, temp: f32, curve: &[CurvePoint]) -> u8 {
    if curve.is_empty() {
        return 50;
    }

    // Step up as long as temperature meets or exceeds the next threshold
    loop {
        let next = match *step {
            None => 0,
            Some(i) => i + 1,
        };
        if next < curve.len() && temp >= curve[next].up_temp_c {
            *step = Some(next);
        } else {
            break;
        }
    }

    // Step down as long as temperature falls to or below current down threshold
    while let Some(i) = *step {
        if temp <= curve[i].down_temp_c {
            *step = if i == 0 { None } else { Some(i - 1) };
        } else {
            break;
        }
    }

    match *step {
        None => 0,
        Some(i) => curve[i].fan_pct,
    }
}
