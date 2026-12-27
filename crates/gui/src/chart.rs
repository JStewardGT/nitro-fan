use std::collections::VecDeque;

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

pub const HISTORY_LEN: usize = 60;

const MIN_TEMP: f32 = 30.0;
const MAX_TEMP: f32 = 100.0;

pub const COLOR_CPU: Color = Color::from_rgb(0.0, 0.82, 0.63); // #00D2A0
pub const COLOR_GPU: Color = Color::from_rgb(1.0, 0.36, 0.24); // #FF5C3D
const COLOR_GRID: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.08);
const COLOR_CRIT: Color = Color::from_rgba(1.0, 0.23, 0.19, 0.55);
const COLOR_LABEL: Color = Color::from_rgba(0.85, 0.88, 0.92, 0.60);

pub struct TempChart<'a> {
    pub cpu_history: &'a VecDeque<Option<f32>>,
    pub gpu_history: &'a VecDeque<Option<f32>>,
    pub critical_temp_c: f32,
}

impl<'a, Message> canvas::Program<Message> for TempChart<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());

        let pad_left = 34.0;
        let pad_right = 8.0;
        let pad_top = 8.0;
        let pad_bottom = 8.0;
        let plot_w = (bounds.width - pad_left - pad_right).max(10.0);
        let plot_h = (bounds.height - pad_top - pad_bottom).max(10.0);

        let y_for = |temp: f32| -> f32 {
            let norm = ((temp - MIN_TEMP) / (MAX_TEMP - MIN_TEMP)).clamp(0.0, 1.0);
            pad_top + plot_h * (1.0 - norm)
        };

        // Background card
        let bg = Path::rounded_rectangle(
            Point::ORIGIN,
            Size::new(bounds.width, bounds.height),
            8.0.into(),
        );
        frame.fill(&bg, Color::from_rgb(0.08, 0.09, 0.12));

        // Horizontal grid lines at 40, 60, 80, 100
        for &temp in &[40.0, 60.0, 80.0, 100.0] {
            let y = y_for(temp);
            let line = Path::line(Point::new(pad_left, y), Point::new(pad_left + plot_w, y));
            frame.stroke(
                &line,
                Stroke::default().with_color(COLOR_GRID).with_width(1.0),
            );
            frame.fill_text(Text {
                content: format!("{temp:.0}°"),
                position: Point::new(4.0, y - 6.0),
                color: COLOR_LABEL,
                size: 10.0.into(),
                ..Text::default()
            });
        }

        // Critical threshold line
        let crit_y = y_for(self.critical_temp_c);
        let mut x = pad_left;
        let end_x = pad_left + plot_w;
        while x < end_x {
            let seg_end = (x + 5.0).min(end_x);
            let dash = Path::line(Point::new(x, crit_y), Point::new(seg_end, crit_y));
            frame.stroke(
                &dash,
                Stroke::default().with_color(COLOR_CRIT).with_width(1.0),
            );
            x += 9.0;
        }

        // Helper to draw a series (plus a dot on the latest sample)
        let draw_series = |frame: &mut Frame, data: &VecDeque<Option<f32>>, color: Color| {
            let len = HISTORY_LEN.max(data.len());
            if len < 2 {
                return;
            }
            let step_x = plot_w / (len - 1) as f32;
            let offset = len.saturating_sub(data.len());
            let mut last_pt: Option<Point> = None;

            let path = Path::new(|b| {
                let mut pen_down = false;
                for (i, sample) in data.iter().enumerate() {
                    if let Some(temp) = sample {
                        let px = pad_left + (offset + i) as f32 * step_x;
                        let py = y_for(*temp);
                        let pt = Point::new(px, py);
                        last_pt = Some(pt);
                        if !pen_down {
                            b.move_to(pt);
                            pen_down = true;
                        } else {
                            b.line_to(pt);
                        }
                    } else {
                        pen_down = false;
                    }
                }
            });

            frame.stroke(&path, Stroke::default().with_color(color).with_width(2.0));
            if let Some(pt) = last_pt {
                let dot = Path::circle(pt, 3.0);
                frame.fill(&dot, color);
            }
        };

        draw_series(&mut frame, self.cpu_history, COLOR_CPU);
        draw_series(&mut frame, self.gpu_history, COLOR_GPU);

        vec![frame.into_geometry()]
    }
}
