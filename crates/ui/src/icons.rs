//! The small pictures next to the names of the pages. They are drawn from
//! lines, so they are sharp at every size of the screen.

use std::f32::consts::TAU;

use eframe::egui::{
    Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, vec2,
};

use crate::{theme::BLUE, window::Page};

/// The picture of the program: a play sign on a disc.
pub fn logo(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
    let painter = ui.painter();
    painter.circle_filled(area.center(), 13.0, BLUE);
    let sign = [(-3.8, -6.0), (6.4, 0.0), (-3.8, 6.0)];
    let sign = sign.map(|(x, y)| area.center() + vec2(x, y)).to_vec();
    painter.add(Shape::convex_polygon(sign, Color32::WHITE, Stroke::NONE));
}

/// Draws the picture of a page in a square of 18 points.
pub fn draw(painter: &Painter, page: Page, centre: Pos2, colour: Color32) {
    let line = Stroke::new(1.5, colour);
    let at = |x: f32, y: f32| centre + vec2(x, y);
    let lines = |points: &[(f32, f32)]| {
        let points = points.iter().map(|&(x, y)| at(x, y)).collect();
        painter.add(Shape::line(points, line));
    };
    let frame = |x: f32, y: f32, width: f32, height: f32, round: f32| {
        let area = Rect::from_center_size(at(x, y), vec2(width, height));
        painter.rect_stroke(area, round, line, StrokeKind::Middle);
    };
    let dot = |x: f32, y: f32| {
        painter.circle_filled(at(x, y), 1.2, colour);
    };
    match page {
        // A picture with a play sign.
        Page::Clips => {
            frame(0.0, 0.0, 16.0, 13.0, 3.0);
            let sign = [(-2.0, -3.2), (3.5, 0.0), (-2.0, 3.2)];
            let sign = sign.map(|(x, y)| at(x, y)).to_vec();
            painter.add(Shape::convex_polygon(sign, colour, Stroke::NONE));
        }
        // A game controller.
        Page::Games => {
            frame(0.0, 0.0, 17.0, 11.0, 5.0);
            lines(&[(-6.0, 0.0), (-2.0, 0.0)]);
            lines(&[(-4.0, -2.0), (-4.0, 2.0)]);
            dot(3.0, 1.5);
            dot(5.5, -1.5);
        }
        // A keyboard.
        Page::Shortcuts => {
            frame(0.0, 0.0, 17.0, 12.0, 3.0);
            for x in [-5.0, -1.7, 1.7, 5.0] {
                dot(x, -2.3);
            }
            lines(&[(-4.0, 2.5), (4.0, 2.5)]);
        }
        // A camera.
        Page::Video => {
            frame(-2.5, 0.0, 11.0, 11.0, 3.0);
            lines(&[(3.0, -1.5), (8.0, -4.5), (8.0, 4.5), (3.0, 1.5)]);
        }
        // Bars of a loud and quiet sound.
        Page::Sound => {
            for (x, height) in [(-7.0, 2.0), (-3.5, 5.0), (0.0, 8.0), (3.5, 4.0), (7.0, 2.0)] {
                lines(&[(x, -height), (x, height)]);
            }
        }
        // A folder.
        Page::Storage => {
            let outline = vec![
                at(-8.0, 6.0),
                at(-8.0, -6.0),
                at(-2.5, -6.0),
                at(-0.5, -3.5),
                at(8.0, -3.5),
                at(8.0, 6.0),
            ];
            painter.add(Shape::closed_line(outline, line));
        }
        // A cog wheel.
        Page::General => {
            painter.circle_stroke(centre, 5.0, line);
            painter.circle_stroke(centre, 1.8, line);
            for i in 0..8 {
                let way = Vec2::angled(TAU * i as f32 / 8.0);
                painter.line_segment([centre + 5.5 * way, centre + 8.0 * way], line);
            }
        }
    }
}
