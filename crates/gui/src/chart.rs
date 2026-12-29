use std::collections::VecDeque;

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

pub const HISTORY_LEN: usize = 60;

const MIN_TEMP: f32 = 30.0;
const MAX_TEMP: f32 = 100.0;

pub const COLOR_CPU: Color = Color::from_rgb(0.0, 0.82, 0.63); // #00D2A0
pub const COLOR_GPU: Color = Color::from_rgb(1.0, 0.36, 0.24); // #FF5C3D
const COLOR_BG: Color = Color::from_rgb(0.085, 0.095, 0.125);
const COLOR_BORDER: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.10);
const COLOR_GRID: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.14);
const COLOR_CRIT: Color = Color::from_rgba(1.0, 0.28, 0.22, 0.65);
const COLOR_LABEL: Color = Color::from_rgba(0.85, 0.88, 0.92, 0.72);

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

        let pad_left = 38.0;
        let pad_right = 10.0;
        let pad_top = 10.0;
        let pad_bottom = 10.0;
        let plot_w = (bounds.width - pad_left - pad_right).max(10.0);
        let plot_h = (bounds.height - pad_top - pad_bottom).max(10.0);

        let y_for = |temp: f32| -> f32 {
            let norm = ((temp - MIN_TEMP) / (MAX_TEMP - MIN_TEMP)).clamp(0.0, 1.0);
            pad_top + plot_h * (1.0 - norm)
        };

        // Card background + subtle border
        let bg = Path::rounded_rectangle(
            Point::new(0.5, 0.5),
            Size::new((bounds.width - 1.0).max(1.0), (bounds.height - 1.0).max(1.0)),
            8.0.into(),
        );
        frame.fill(&bg, COLOR_BG);
        frame.stroke(
            &bg,
            Stroke::default().with_color(COLOR_BORDER).with_width(1.0),
        );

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
                position: Point::new(6.0, y - 6.0),
                color: COLOR_LABEL,
                size: 10.0.into(),
                ..Text::default()
            });
        }

        // Critical threshold dashed line
        let crit_y = y_for(self.critical_temp_c);
        let mut x = pad_left;
        let end_x = pad_left + plot_w;
        while x < end_x {
            let seg_end = (x + 6.0).min(end_x);
            let dash = Path::line(Point::new(x, crit_y), Point::new(seg_end, crit_y));
            frame.stroke(
                &dash,
                Stroke::default().with_color(COLOR_CRIT).with_width(1.2),
            );
            x += 11.0;
        }

        // Draw temperature curve + latest dot
        let draw_series = |frame: &mut Frame, data: &VecDeque<Option<f32>>, color: Color| {
            if data.is_empty() {
                return;
            }
            let slots = HISTORY_LEN.max(data.len());
            let step_x = plot_w / (slots.saturating_sub(1).max(1)) as f32;
            let offset = slots.saturating_sub(data.len());

            let mut points: Vec<Point> = Vec::with_capacity(data.len());
            for (i, sample) in data.iter().enumerate() {
                if let Some(temp) = sample {
                    let px = pad_left + (offset + i) as f32 * step_x;
                    let py = y_for(*temp);
                    points.push(Point::new(px, py));
                }
            }

            if points.len() >= 2 {
                let path = Path::new(|b| {
                    b.move_to(points[0]);
                    for &pt in &points[1..] {
                        b.line_to(pt);
                    }
                });
                frame.stroke(&path, Stroke::default().with_color(color).with_width(2.2));
            }

            if let Some(&last_pt) = points.last() {
                let dot = Path::circle(last_pt, 3.5);
                frame.fill(&dot, color);
            }
        };

        draw_series(&mut frame, self.cpu_history, COLOR_CPU);
        draw_series(&mut frame, self.gpu_history, COLOR_GPU);

        vec![frame.into_geometry()]
    }
}
