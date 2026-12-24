//! Small line drawings, 16 by 16, made of a few strokes each.

use deskside_host::feed::Icon;
use eframe::egui::{Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Look,
    Screen,
    File,
    Command,
    Download,
    Open,
    Hand,
    Undo,
    Copy,
    List,
    Tick,
    Cross,
    Down,
}

impl Glyph {
    pub fn of(icon: Icon) -> Self {
        match icon {
            Icon::Look | Icon::Message => Self::Look,
            Icon::Screen => Self::Screen,
            Icon::File => Self::File,
            Icon::Command => Self::Command,
            Icon::Download => Self::Download,
            Icon::Open => Self::Open,
            Icon::Hand => Self::Hand,
            Icon::Undo => Self::Undo,
        }
    }

    pub fn paint(self, painter: &Painter, at: Pos2, stroke: Stroke) {
        let line = |points: &[(f32, f32)]| {
            let points = points.iter().map(|(x, y)| at + vec2(*x, *y)).collect();
            painter.add(Shape::line(points, stroke));
        };
        let shape = |points: &[(f32, f32)]| {
            let points = points.iter().map(|(x, y)| at + vec2(*x, *y)).collect();
            painter.add(Shape::closed_line(points, stroke));
        };
        let frame = |x: f32, y: f32, w: f32, h: f32, round: u8| {
            let rect = Rect::from_min_size(at + vec2(x, y), vec2(w, h));
            painter.rect_stroke(rect, round, stroke, StrokeKind::Middle);
        };
        match self {
            Self::Look => {
                painter.circle_stroke(at + vec2(7.0, 7.0), 4.7, stroke);
                line(&[(10.5, 10.5), (14.0, 14.0)]);
            }
            Self::Screen => {
                frame(1.7, 2.7, 12.6, 8.6, 2);
                line(&[(5.5, 13.9), (10.5, 13.9)]);
            }
            Self::File => {
                shape(&[(3.0, 1.8), (9.2, 1.8), (13.0, 5.6), (13.0, 14.2), (3.0, 14.2)]);
                line(&[(9.2, 1.8), (9.2, 5.6), (13.0, 5.6)]);
            }
            Self::Command => {
                frame(1.7, 2.4, 12.6, 11.2, 3);
                line(&[(4.8, 6.0), (6.9, 8.0), (4.8, 10.0)]);
                line(&[(8.6, 10.2), (11.2, 10.2)]);
            }
            Self::Download => {
                line(&[(8.0, 1.8), (8.0, 9.8)]);
                line(&[(4.7, 6.7), (8.0, 10.0), (11.3, 6.7)]);
                line(&[(2.2, 11.0), (2.2, 14.0), (13.8, 14.0), (13.8, 11.0)]);
            }
            Self::Open => {
                line(&[(7.0, 3.0), (2.4, 3.0), (2.4, 13.6), (13.0, 13.6), (13.0, 9.0)]);
                line(&[(9.6, 2.4), (13.6, 2.4), (13.6, 6.4)]);
                line(&[(13.4, 2.6), (7.6, 8.4)]);
            }
            Self::Hand => shape(&[(3.4, 2.2), (13.4, 7.4), (8.9, 8.9), (7.2, 13.6)]),
            Self::Undo => {
                line(&[(5.6, 2.6), (2.4, 5.8), (5.6, 9.0)]);
                let mut points = vec![(2.4, 5.8), (9.6, 5.8)];
                points.extend((0..=8u8).map(|n| {
                    let turn = f32::from(n) * std::f32::consts::PI / 8.0;
                    (9.6 + 3.8 * turn.sin(), 9.6 - 3.8 * turn.cos())
                }));
                points.push((6.4, 13.4));
                line(&points);
            }
            Self::Copy => {
                frame(5.7, 5.7, 8.6, 8.6, 2);
                line(&[(3.6, 10.3), (1.7, 9.4), (1.7, 2.6), (2.6, 1.7), (9.4, 1.7), (10.3, 3.6)]);
            }
            Self::List => {
                line(&[(2.0, 4.0), (14.0, 4.0)]);
                line(&[(2.0, 8.0), (14.0, 8.0)]);
                line(&[(2.0, 12.0), (9.0, 12.0)]);
            }
            Self::Tick => line(&[(3.0, 8.6), (6.3, 11.9), (13.0, 5.0)]),
            Self::Cross => {
                line(&[(4.0, 4.0), (12.0, 12.0)]);
                line(&[(12.0, 4.0), (4.0, 12.0)]);
            }
            Self::Down => line(&[(4.5, 6.3), (8.0, 9.8), (11.5, 6.3)]),
        }
    }
}
