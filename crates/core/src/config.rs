use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub up_temp_c: f32,
    pub down_temp_c: f32,
    pub fan_pct: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub poll_interval_ms: u64,
    pub min_mode_duty_pct: u8,
    pub cpu_critical_temp_c: f32,
    pub gpu_critical_temp_c: f32,
    pub safety_release_temp_c: f32,
    pub cross_cool_trigger_c: f32,
    pub cross_cool_floor_pct: u8,
    pub cpu_curve: Vec<CurvePoint>,
    pub gpu_curve: Vec<CurvePoint>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            poll_interval_ms: 2000,
            min_mode_duty_pct: 20,
            cpu_critical_temp_c: 85.0,
            gpu_critical_temp_c: 82.0,
            safety_release_temp_c: 75.0,
            cross_cool_trigger_c: 75.0,
            cross_cool_floor_pct: 45,
            cpu_curve: default_cpu_curve(),
            gpu_curve: default_gpu_curve(),
        }
    }
}

pub fn default_cpu_curve() -> Vec<CurvePoint> {
    vec![
        CurvePoint {
            up_temp_c: 45.0,
            down_temp_c: 40.0,
            fan_pct: 20,
        },
        CurvePoint {
            up_temp_c: 52.0,
            down_temp_c: 47.0,
            fan_pct: 30,
        },
        CurvePoint {
            up_temp_c: 60.0,
            down_temp_c: 54.0,
            fan_pct: 45,
        },
        CurvePoint {
            up_temp_c: 68.0,
            down_temp_c: 62.0,
            fan_pct: 60,
        },
        CurvePoint {
            up_temp_c: 76.0,
            down_temp_c: 70.0,
            fan_pct: 78,
        },
        CurvePoint {
            up_temp_c: 84.0,
            down_temp_c: 78.0,
            fan_pct: 100,
        },
    ]
}

pub fn default_gpu_curve() -> Vec<CurvePoint> {
    vec![
        CurvePoint {
            up_temp_c: 45.0,
            down_temp_c: 40.0,
            fan_pct: 20,
        },
        CurvePoint {
            up_temp_c: 52.0,
            down_temp_c: 47.0,
            fan_pct: 30,
        },
        CurvePoint {
            up_temp_c: 60.0,
            down_temp_c: 54.0,
            fan_pct: 45,
        },
        CurvePoint {
            up_temp_c: 68.0,
            down_temp_c: 62.0,
            fan_pct: 60,
        },
        CurvePoint {
            up_temp_c: 75.0,
            down_temp_c: 69.0,
            fan_pct: 78,
        },
        CurvePoint {
            up_temp_c: 82.0,
            down_temp_c: 76.0,
            fan_pct: 100,
        },
    ]
}

impl Config {
    pub fn sanitize(&mut self) {
        self.poll_interval_ms = self.poll_interval_ms.clamp(500, 10_000);
        self.min_mode_duty_pct = self.min_mode_duty_pct.min(100);
        self.cross_cool_floor_pct = self.cross_cool_floor_pct.min(100);
        self.cpu_critical_temp_c = self.cpu_critical_temp_c.clamp(70.0, 98.0);
        self.gpu_critical_temp_c = self.gpu_critical_temp_c.clamp(68.0, 95.0);
        let max_release = (self.cpu_critical_temp_c.min(self.gpu_critical_temp_c) - 3.0).max(50.0);
        self.safety_release_temp_c = self.safety_release_temp_c.clamp(50.0, max_release);

        if self.cpu_curve.is_empty() {
            self.cpu_curve = default_cpu_curve();
        }
        if self.gpu_curve.is_empty() {
            self.gpu_curve = default_gpu_curve();
        }

        sanitize_curve(&mut self.cpu_curve);
        sanitize_curve(&mut self.gpu_curve);
    }

    pub fn load_or_default(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(content) => match toml::from_str::<Config>(&content) {
                Ok(mut cfg) => {
                    cfg.sanitize();
                    cfg
                }
                Err(e) => {
                    eprintln!("nitro-fan-core: failed to parse config {}: {e}, using defaults", path.display());
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut cfg = self.clone();
        cfg.sanitize();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(&cfg)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(path, encoded)
    }
}

fn sanitize_curve(curve: &mut [CurvePoint]) {
    for pt in curve.iter_mut() {
        pt.fan_pct = pt.fan_pct.min(100);
        pt.up_temp_c = pt.up_temp_c.clamp(20.0, 105.0);
        pt.down_temp_c = pt.down_temp_c.clamp(15.0, pt.up_temp_c);
    }
    curve.sort_by(|a, b| a.up_temp_c.total_cmp(&b.up_temp_c));
}
