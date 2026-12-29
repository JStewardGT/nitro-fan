pub mod config;
pub mod curve;
pub mod protocol;

pub use config::{Config, CurvePoint};
pub use curve::{FanControllerState, FanDecision};
pub use protocol::{
    send_request, FanMode, Request, Response, TelemetrySnapshot, DEFAULT_CONFIG_PATH,
    DEFAULT_SOCKET_PATH, MAX_FAN_RPM,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_curve_hysteresis_up_and_down() {
        let cfg = Config::default();
        let mut st = FanControllerState::new();

        // Below first threshold (45°C) -> 0%
        let d = st.evaluate(FanMode::Auto, Some(40.0), Some(38.0), &cfg);
        assert_eq!(d.cpu_pct, 0);
        assert_eq!(d.gpu_pct, 0);

        // Hit 52°C -> 30%
        let d = st.evaluate(FanMode::Auto, Some(52.0), Some(38.0), &cfg);
        assert_eq!(d.cpu_pct, 30);

        // Cool slightly to 49°C (above down_temp 47°C) -> stays at 30%
        let d = st.evaluate(FanMode::Auto, Some(49.0), Some(38.0), &cfg);
        assert_eq!(d.cpu_pct, 30);

        // Cool to 47°C -> drops to 20%
        let d = st.evaluate(FanMode::Auto, Some(47.0), Some(38.0), &cfg);
        assert_eq!(d.cpu_pct, 20);

        // Cool to 39°C -> drops to 0%
        let d = st.evaluate(FanMode::Auto, Some(39.0), Some(38.0), &cfg);
        assert_eq!(d.cpu_pct, 0);
    }

    #[test]
    fn auto_cross_cooling_activates_other_fan() {
        let cfg = Config::default();
        let mut st = FanControllerState::new();

        // CPU hot (76°C), GPU cold (40°C) -> GPU fan must be >= cross_cool_floor_pct (45%)
        let d = st.evaluate(FanMode::Auto, Some(76.0), Some(40.0), &cfg);
        assert_eq!(d.cpu_pct, 78);
        assert!(d.gpu_pct >= cfg.cross_cool_floor_pct);
    }

    #[test]
    fn min_mode_respects_floor_and_triggers_safety_override() {
        let cfg = Config::default();
        let mut st = FanControllerState::new();

        // Normal temp in Min mode -> 20%
        let d = st.evaluate(FanMode::Min, Some(55.0), Some(50.0), &cfg);
        assert_eq!(d.cpu_pct, 20);
        assert_eq!(d.gpu_pct, 20);
        assert!(!d.safety_override_active);
        assert!(d.safety_reason.is_none());

        // CPU hits critical 85°C in Min mode -> override engages
        let d = st.evaluate(FanMode::Min, Some(85.0), Some(50.0), &cfg);
        assert!(d.safety_override_active);
        assert!(d.safety_reason.unwrap().contains("CPU"));
        assert!(d.cpu_pct >= 85);
        assert!(d.gpu_pct >= 85);
        assert!(d.coolboost);

        // Still above release temp (75°C) -> stays latched
        let d = st.evaluate(FanMode::Min, Some(78.0), Some(60.0), &cfg);
        assert!(d.safety_override_active);
        assert!(d.cpu_pct >= 85);

        // Extreme GPU temp -> 100%
        let d = st.evaluate(FanMode::Min, Some(70.0), Some(86.0), &cfg);
        assert!(d.safety_override_active);
        assert_eq!(d.cpu_pct, 100);
        assert_eq!(d.gpu_pct, 100);

        // Both drop to <= 75°C -> releases back to Min 20%
        let d = st.evaluate(FanMode::Min, Some(74.0), Some(70.0), &cfg);
        assert!(!d.safety_override_active);
        assert!(d.safety_reason.is_none());
        assert_eq!(d.cpu_pct, 20);
        assert_eq!(d.gpu_pct, 20);
    }

    #[test]
    fn max_mode_runs_full_speed() {
        let cfg = Config::default();
        let mut st = FanControllerState::new();

        let d = st.evaluate(FanMode::Max, Some(40.0), Some(35.0), &cfg);
        assert_eq!(d.cpu_pct, 100);
        assert_eq!(d.gpu_pct, 100);
        assert!(d.coolboost);
    }

    #[test]
    fn missing_cpu_sensor_failsafe() {
        let cfg = Config::default();
        let mut st = FanControllerState::new();

        let d = st.evaluate(FanMode::Auto, None, None, &cfg);
        assert_eq!(d.cpu_pct, 60);
        assert_eq!(d.gpu_pct, 0);
    }

    #[test]
    fn protocol_and_config_roundtrip() {
        let cfg = Config::default();
        let toml_str = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&toml_str).unwrap();
        assert_eq!(cfg, parsed);

        let req = Request::SetMode { mode: FanMode::Max };
        let json = serde_json::to_string(&req).unwrap();
        let parsed_req: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(parsed_req, Request::SetMode { mode: FanMode::Max }));

        let snap = TelemetrySnapshot {
            cpu_temp_c: Some(54.5),
            gpu_temp_c: Some(43.0),
            cpu_fan_rpm: 2450,
            gpu_fan_rpm: 2100,
            cpu_fan_target_pct: 30,
            gpu_fan_target_pct: 30,
            mode: FanMode::Auto,
            safety_override_active: false,
            safety_reason: None,
            coolboost: false,
            ec_connected: true,
            timestamp_unix_ms: 123456,
            cpu_history: vec![Some(52.0), Some(54.5)],
            gpu_history: vec![Some(42.0), Some(43.0)],
        };
        let resp = Response::Status(snap.clone());
        let rjson = serde_json::to_string(&resp).unwrap();
        let parsed_resp: Response = serde_json::from_str(&rjson).unwrap();
        match parsed_resp {
            Response::Status(s) => assert_eq!(s, snap),
            _ => panic!("unexpected response"),
        }
    }
}
