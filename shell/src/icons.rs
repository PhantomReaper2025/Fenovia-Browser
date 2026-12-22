//! Every chrome icon, traced from the inline SVG paths in ui/index.html:
//! 24-unit grid, `fill:none`, stroke-width 1.7, round caps/joins
//! (the menu dots at stroke-width 3).

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

/// Icons are drawn at the SVG's rendered size (18px in `.ib` buttons,
/// 14px in tabs/window controls).
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Back,
    Forward,
    Reload,
    Home,
    Search,
    Star,
    History,
    Downloads,
    Shield,
    Menu,
    Plus,
    Minus,
    Square,
    Close,
}

pub fn draw_icon(painter: &Painter, centre: Pos2, size: f32, icon: Icon, colour: Color32) {
    let scale = size / 24.0;
    let origin = Pos2::new(centre.x - 12.0 * scale, centre.y - 12.0 * scale);
    let p = |x: f32, y: f32| Pos2::new(origin.x + x * scale, origin.y + y * scale);
    let stroke = Stroke::new(1.7 * scale, colour);
    // Segments + joint discs: round joins/caps like the SVG
    // (stroke-linecap/linejoin:round), instead of miter spikes.
    let line = |points: &[(f32, f32)]| {
        let pts: Vec<Pos2> = points.iter().map(|&(x, y)| p(x, y)).collect();
        for w in pts.windows(2) {
            painter.line_segment([w[0], w[1]], stroke);
        }
        for &pt in &pts {
            painter.circle_filled(pt, stroke.width / 2.0, colour);
        }
    };
    let cubic = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| {
        (0..=16)
            .map(|i| {
                let t = i as f32 / 16.0;
                let u = 1.0 - t;
                p(
                    u * u * u * a.0
                        + 3.0 * u * u * t * b.0
                        + 3.0 * u * t * t * c.0
                        + t * t * t * d.0,
                    u * u * u * a.1
                        + 3.0 * u * u * t * b.1
                        + 3.0 * u * t * t * c.1
                        + t * t * t * d.1,
                )
            })
            .collect::<Vec<_>>()
    };
    match icon {
        // M19 12H5m6-6-6 6 6 6
        Icon::Back => {
            line(&[(19.0, 12.0), (5.0, 12.0)]);
            line(&[(11.0, 6.0), (5.0, 12.0), (11.0, 18.0)]);
        }
        // M5 12h14m-6-6 6 6-6 6
        Icon::Forward => {
            line(&[(5.0, 12.0), (19.0, 12.0)]);
            line(&[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)]);
        }
        // M20 11a8 8 0 1 0-2 6M20 4v7h-7
        Icon::Reload => {
            // Centre (12,12) r=8; from (20,11) the long way round
            // (sweep flag 0: through the top) to (18,17).
            let start = (11.0f32 - 12.0).atan2(20.0 - 12.0);
            let end = -2.0 * std::f32::consts::PI + (17.0f32 - 12.0).atan2(18.0 - 12.0);
            let points: Vec<Pos2> = (0..=32)
                .map(|i| {
                    let a = start + (end - start) * (i as f32 / 32.0);
                    p(12.0 + 8.0 * a.cos(), 12.0 + 8.0 * a.sin())
                })
                .collect();
            for w in points.windows(2) {
                painter.line_segment([w[0], w[1]], stroke);
            }
            for &pt in &points {
                painter.circle_filled(pt, stroke.width / 2.0, colour);
            }
            line(&[(20.0, 4.0), (20.0, 11.0), (13.0, 11.0)]);
        }
        // M4 11 12 4l8 7v9h-5v-6H9v6H4z
        Icon::Home => {
            line(&[
                (4.0, 11.0),
                (12.0, 4.0),
                (20.0, 11.0),
                (20.0, 20.0),
                (15.0, 20.0),
                (15.0, 14.0),
                (9.0, 14.0),
                (9.0, 20.0),
                (4.0, 20.0),
                (4.0, 11.0),
            ]);
        }
        // <circle cx="11" cy="11" r="7"/><path d="m20 20-4-4"/>
        Icon::Search => {
            painter.circle_stroke(p(11.0, 11.0), 7.0 * scale, stroke);
            line(&[(20.0, 20.0), (16.0, 16.0)]);
        }
        // m12 4 2.4 5 5.6.7-4 3.9 1 5.4-5-2.7-5 2.7 1-5.4-4-3.9 5.6-.7z
        Icon::Star => {
            line(&[
                (12.0, 4.0),
                (14.4, 9.0),
                (20.0, 9.7),
                (16.0, 13.6),
                (17.0, 19.0),
                (12.0, 16.3),
                (7.0, 19.0),
                (8.0, 13.6),
                (4.0, 9.7),
                (9.6, 9.0),
                (12.0, 4.0),
            ]);
        }
        // <circle cx="12" cy="12" r="8"/><path d="M12 8v4l3 2"/>
        Icon::History => {
            painter.circle_stroke(p(12.0, 12.0), 8.0 * scale, stroke);
            line(&[(12.0, 8.0), (12.0, 12.0), (15.0, 14.0)]);
        }
        // M12 4v11m-5-5 5 5 5-5M5 20h14
        Icon::Downloads => {
            line(&[(12.0, 4.0), (12.0, 15.0)]);
            line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            line(&[(5.0, 20.0), (19.0, 20.0)]);
        }
        // M12 3 5 6v6c0 5 3 7.5 7 9 4-1.5 7-4 7-9V6z
        Icon::Shield => {
            let mut pts = vec![p(12.0, 3.0), p(5.0, 6.0), p(5.0, 12.0)];
            pts.extend(cubic((5.0, 12.0), (5.0, 17.0), (8.0, 19.5), (12.0, 21.0)));
            pts.extend(cubic(
                (12.0, 21.0),
                (16.0, 19.5),
                (19.0, 17.0),
                (19.0, 12.0),
            ));
            pts.push(p(19.0, 6.0));
            pts.push(p(12.0, 3.0));
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], stroke);
            }
            for &pt in &pts {
                painter.circle_filled(pt, stroke.width / 2.0, colour);
            }
        }
        // M5 12h.01M12 12h.01M19 12h.01 at stroke-width 3
        Icon::Menu => {
            for x in [5.0, 12.0, 19.0] {
                painter.circle_filled(p(x, 12.0), 1.5 * scale, colour);
            }
        }
        // M12 5v14M5 12h14
        Icon::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        // M5 12h14
        Icon::Minus => {
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        // <rect x="5" y="5" width="14" height="14" rx="3"/>
        Icon::Square => {
            let rect = Rect::from_min_max(p(5.0, 5.0), p(19.0, 19.0));
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same((3.0 * scale).round() as u8),
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        // M6 6l12 12M18 6 6 18
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
    }
}
