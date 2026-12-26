//! Icons, drawn as shapes so that they are sharp at any size.

use eframe::egui::{vec2, Color32, Pos2, Rect, Shape, Stroke, StrokeKind, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Add,
    Extract,
    Test,
    View,
    Delete,
    Find,
    Wizard,
    Info,
    Repair,
    Comment,
    Protect,
    Sfx,
    Virus,
    Up,
    Folder,
    File,
    Archive,
}

const BLUE: Color32 = Color32::from_rgb(52, 120, 220);
const GREEN: Color32 = Color32::from_rgb(38, 160, 95);
const RED: Color32 = Color32::from_rgb(214, 69, 65);
const AMBER: Color32 = Color32::from_rgb(236, 160, 40);
const PURPLE: Color32 = Color32::from_rgb(130, 90, 200);
const TEAL: Color32 = Color32::from_rgb(25, 150, 160);
const GRAY: Color32 = Color32::from_rgb(120, 130, 145);

/// Draws an icon into a square of `rect`.
pub fn paint(ui: &Ui, rect: Rect, icon: Icon) {
    let side = rect.width().min(rect.height());
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    let at = |x: f32, y: f32| square.min + vec2(x, y) * side / 24.0;
    let area = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_max(at(x, y), at(x + w, y + h));
    let p = ui.painter();
    let unit = side / 24.0;
    let line = |points: &[(f32, f32)], width: f32, color: Color32| {
        let points: Vec<Pos2> = points.iter().map(|(x, y)| at(*x, *y)).collect();
        p.add(Shape::line(points, Stroke::new(width * unit, color)));
    };
    let fill = |points: &[(f32, f32)], color: Color32| {
        let points: Vec<Pos2> = points.iter().map(|(x, y)| at(*x, *y)).collect();
        p.add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    let block = |x, y, w, h, r: f32, color| {
        p.rect_filled(area(x, y, w, h), r * unit, color);
    };
    // A box with a zip down the middle is the sign for an archive.
    let archive = |color: Color32| {
        block(2.0, 8.0, 20.0, 13.0, 2.0, color);
        block(2.0, 4.0, 20.0, 5.0, 1.5, color.gamma_multiply(0.75));
        for i in 0..5 {
            let x = if i % 2 == 0 { 10.4 } else { 12.2 };
            block(x, 5.0 + i as f32 * 2.2, 1.6, 1.6, 0.2, Color32::WHITE);
        }
        block(10.4, 16.0, 3.4, 3.4, 0.8, Color32::WHITE);
    };
    let white = Color32::WHITE;
    match icon {
        Icon::Add => {
            archive(BLUE);
            p.circle_filled(at(18.5, 18.0), 5.0 * unit, GREEN);
            line(&[(18.5, 15.2), (18.5, 20.8)], 1.6, white);
            line(&[(15.7, 18.0), (21.3, 18.0)], 1.6, white);
        }
        Icon::Extract => {
            archive(AMBER);
            p.circle_filled(at(18.5, 18.0), 5.0 * unit, BLUE);
            line(&[(18.5, 15.0), (18.5, 20.6)], 1.6, white);
            line(&[(16.2, 18.5), (18.5, 20.9), (20.8, 18.5)], 1.6, white);
        }
        Icon::Test => {
            archive(GRAY);
            p.circle_filled(at(18.0, 17.5), 5.5 * unit, GREEN);
            line(&[(15.4, 17.6), (17.4, 19.7), (20.8, 15.4)], 1.7, white);
        }
        Icon::View => {
            block(4.0, 2.0, 14.0, 20.0, 1.5, Color32::from_rgb(235, 240, 248));
            p.rect_stroke(
                area(4.0, 2.0, 14.0, 20.0),
                1.5 * unit,
                Stroke::new(unit, GRAY),
                StrokeKind::Inside,
            );
            for y in [6.0, 9.0, 12.0] {
                line(&[(7.0, y), (15.0, y)], 1.1, GRAY);
            }
            fill(
                &[(10.0, 17.5), (15.5, 13.8), (21.0, 17.5), (15.5, 21.2)],
                TEAL,
            );
            p.circle_filled(at(15.5, 17.5), 1.9 * unit, white);
        }
        Icon::Delete => {
            fill(&[(5.0, 8.0), (19.0, 8.0), (17.5, 22.0), (6.5, 22.0)], RED);
            block(3.5, 4.5, 17.0, 2.5, 1.0, RED);
            block(9.0, 2.0, 6.0, 3.0, 1.0, RED);
            for x in [9.0, 12.0, 15.0] {
                line(&[(x, 10.5), (x, 19.5)], 1.2, white);
            }
        }
        Icon::Find => {
            p.circle_stroke(at(10.0, 10.0), 6.5 * unit, Stroke::new(2.6 * unit, BLUE));
            line(&[(15.0, 15.0), (21.0, 21.0)], 3.4, GRAY);
        }
        Icon::Wizard => {
            line(&[(4.0, 20.0), (15.0, 9.0)], 3.2, PURPLE);
            for (x, y, r) in [(17.5, 6.0, 4.2), (7.0, 6.5, 2.4), (19.5, 15.0, 2.2)] {
                fill(
                    &[(x, y - r), (x + r * 0.3, y), (x, y + r), (x - r * 0.3, y)],
                    AMBER,
                );
                fill(
                    &[(x - r, y), (x, y - r * 0.3), (x + r, y), (x, y + r * 0.3)],
                    AMBER,
                );
            }
        }
        Icon::Info => {
            p.circle_filled(at(12.0, 12.0), 10.0 * unit, BLUE);
            p.circle_filled(at(12.0, 7.2), 1.5 * unit, white);
            line(&[(12.0, 10.5), (12.0, 17.5)], 2.6, white);
        }
        Icon::Repair => {
            block(2.0, 8.0, 20.0, 13.0, 2.0, TEAL);
            block(8.0, 4.0, 8.0, 5.0, 1.5, TEAL.gamma_multiply(0.75));
            block(10.6, 10.0, 2.8, 9.0, 0.5, white);
            block(7.5, 13.1, 9.0, 2.8, 0.5, white);
        }
        Icon::Comment => {
            block(2.0, 3.0, 20.0, 14.0, 3.0, AMBER);
            fill(&[(6.0, 16.0), (12.0, 16.0), (6.0, 22.0)], AMBER);
            for y in [7.5, 11.5] {
                line(&[(6.0, y), (18.0, y)], 1.5, white);
            }
        }
        Icon::Protect | Icon::Virus => {
            let color = if icon == Icon::Protect { GREEN } else { PURPLE };
            let shield = [
                (12.0, 1.5),
                (21.0, 5.0),
                (20.0, 14.0),
                (12.0, 22.5),
                (4.0, 14.0),
                (3.0, 5.0),
            ];
            fill(&shield, color);
            if icon == Icon::Protect {
                line(&[(8.0, 11.5), (11.0, 14.8), (16.5, 8.2)], 2.0, white);
            } else {
                p.circle_filled(at(12.0, 11.5), 3.2 * unit, white);
                for (x, y) in [(6.8, 8.0), (17.2, 8.0), (6.8, 15.0), (17.2, 15.0)] {
                    line(&[(12.0, 11.5), (x, y)], 1.2, white);
                }
            }
        }
        Icon::Sfx => {
            block(2.0, 3.0, 20.0, 18.0, 2.0, GRAY);
            block(3.5, 7.5, 17.0, 12.0, 1.0, white);
            fill(&[(10.0, 10.0), (16.0, 13.5), (10.0, 17.0)], GREEN);
        }
        Icon::Up => {
            line(&[(12.0, 20.0), (12.0, 5.0)], 2.6, BLUE);
            line(&[(5.5, 11.0), (12.0, 4.5), (18.5, 11.0)], 2.6, BLUE);
        }
        Icon::Folder => {
            block(2.0, 4.0, 9.0, 6.0, 1.5, AMBER.gamma_multiply(0.8));
            block(2.0, 6.5, 20.0, 14.0, 1.8, AMBER);
        }
        Icon::File => {
            let paper = Color32::from_rgb(236, 240, 246);
            block(5.0, 2.0, 14.0, 20.0, 1.2, paper);
            p.rect_stroke(
                area(5.0, 2.0, 14.0, 20.0),
                1.2 * unit,
                Stroke::new(unit, GRAY),
                StrokeKind::Inside,
            );
            for y in [7.0, 11.0, 15.0] {
                line(&[(8.0, y), (16.0, y)], 1.0, GRAY);
            }
        }
        Icon::Archive => archive(BLUE),
    }
}
