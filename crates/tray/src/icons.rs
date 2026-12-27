use ksni::Icon;
use nitro_fan_core::FanMode;

const SIZE: usize = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Auto,
    Min,
    Max,
    Warning,
    Disconnected,
}

impl IconKind {
    pub fn from_state(connected: bool, mode: FanMode, safety_override: bool) -> Self {
        if !connected {
            return IconKind::Disconnected;
        }
        if safety_override {
            return IconKind::Warning;
        }
        match mode {
            FanMode::Auto => IconKind::Auto,
            FanMode::Min => IconKind::Min,
            FanMode::Max => IconKind::Max,
        }
    }

    fn color(self) -> (u8, u8, u8) {
        match self {
            IconKind::Auto => (0x00, 0xD2, 0xA0),         // Emerald/cyan
            IconKind::Min => (0x4D, 0xA6, 0xFF),          // Soft blue
            IconKind::Max => (0xFF, 0x3B, 0x30),          // Nitro red
            IconKind::Warning => (0xFF, 0xB0, 0x20),      // Amber alert
            IconKind::Disconnected => (0x80, 0x80, 0x80), // Muted gray
        }
    }
}

/// Generates a crisp 22x22 ARGB32 fan icon with a colored status ring.
pub fn build_icon(kind: IconKind) -> Vec<Icon> {
    let (cr, cg, cb) = kind.color();
    let mut data = vec![0u8; SIZE * SIZE * 4];
    let center = (SIZE as f32 - 1.0) / 2.0;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let angle = dy.atan2(dx);

            let mut alpha: f32 = 0.0;
            let (mut r, mut g, mut b) = (cr, cg, cb);

            // Outer status ring (radius ~8.5 to 10.2)
            if (8.3..=10.3).contains(&dist) {
                let edge = ((dist - 8.3).min(10.3 - dist) * 2.0).clamp(0.0, 1.0);
                alpha = alpha.max(edge);
            }

            // Inner dark background disc for contrast on light/dark panels
            if dist < 8.4 {
                alpha = alpha.max(0.82);
                r = 0x16;
                g = 0x19;
                b = 0x20;
            }

            // 4 curved fan blades
            if (1.8..=7.4).contains(&dist) {
                let twist = dist * 0.16;
                let lobe = ((angle - twist) * 4.0).sin();
                if lobe > 0.25 {
                    let blade_a = ((lobe - 0.25) * 2.2).clamp(0.0, 1.0);
                    alpha = alpha.max(blade_a);
                    r = ((r as f32) * (1.0 - blade_a) + (cr as f32) * blade_a) as u8;
                    g = ((g as f32) * (1.0 - blade_a) + (cg as f32) * blade_a) as u8;
                    b = ((b as f32) * (1.0 - blade_a) + (cb as f32) * blade_a) as u8;
                }
            }

            // Center hub
            if dist <= 2.3 {
                alpha = 1.0;
                r = cr;
                g = cg;
                b = cb;
            }

            let idx = (y * SIZE + x) * 4;
            data[idx] = (alpha * 255.0).round() as u8;
            data[idx + 1] = r;
            data[idx + 2] = g;
            data[idx + 3] = b;
        }
    }

    vec![Icon {
        width: SIZE as i32,
        height: SIZE as i32,
        data,
    }]
}
