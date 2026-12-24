//! The desk lamp. It is on exactly while someone is connected.

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::look::{LAMP, WALL, WALL_LIT, mix};

/// Paints the wall and the lamp. `glow` goes from 0 (off) to 1 (on).
pub fn paint(painter: &Painter, wall: Rect, glow: f32) {
    painter.rect_filled(wall, 0.0, mix(WALL, WALL_LIT, glow));
    let floor = wall.bottom();
    let at = |left: f32, up: f32| pos2(wall.right() - left, floor - up);

    // The opening of the shade, and where its light reaches the desk.
    let (inner, outer) = (at(92.0, 50.0), at(130.0, 78.0));
    if glow > 0.0 {
        let near = LAMP.gamma_multiply(0.62 * glow);
        let far = LAMP.gamma_multiply(0.10 * glow);
        let mut light = Mesh::default();
        for (point, colour) in [
            (outer, near),
            (inner, near),
            (at(58.0, 0.0), far),
            (pos2(wall.left(), floor), far),
            (pos2(wall.left(), floor - 40.0), Color32::TRANSPARENT),
        ] {
            light.colored_vertex(point, colour);
        }
        light.add_triangle(0, 1, 2);
        light.add_triangle(0, 2, 3);
        light.add_triangle(0, 3, 4);
        painter.add(Shape::mesh(light));
    }

    let metal = mix(
        Color32::from_rgb(0x8f, 0xa0, 0xbd),
        Color32::from_rgb(0xf4, 0xf6, 0xfa),
        glow,
    );
    let arm = Stroke::new(4.0, metal);
    let (foot, elbow, head) = (at(46.0, 6.0), at(26.0, 60.0), at(88.0, 88.0));
    painter.line_segment([foot, elbow], arm);
    painter.line_segment([elbow, head], arm);
    painter.circle_filled(elbow, 5.0, metal);
    painter.rect_filled(Rect::from_min_max(at(74.0, 7.0), at(18.0, 0.0)), 3.0, metal);

    if glow > 0.0 {
        let bulb = Pos2::new((inner.x + outer.x) / 2.0, (inner.y + outer.y) / 2.0) + vec2(4.0, -5.0);
        painter.circle_filled(bulb, 13.0, mix(WALL_LIT, LAMP, glow));
    }
    // The shade: narrow where it meets the arm, wide at the opening.
    let (tip, side) = (at(80.0, 96.0), at(95.0, 107.0));
    painter.add(Shape::convex_polygon(
        vec![tip, side, outer, inner],
        metal,
        Stroke::NONE,
    ));
    painter.circle_filled(tip + vec2(-6.0, -4.0), 8.5, metal);
}
