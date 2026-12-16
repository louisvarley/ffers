//! The glass dashboard's key glyphs, rasterised once from SVG path data.
//!
//! Every glyph is drawn on a 24x24 grid in one ink: solid shapes, dim shapes (a third of the ink
//! with a full outline) and knock-outs. [`render`] returns a coverage mask the dashboard colours
//! (pale when off, orange when on). Nothing here reads game files; the shapes are the port's own.

use svgtypes::{SimplePathSegment, SimplifyingPathParser};
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash,
    Transform,
};

/// Flight, map, status and station display glyphs.
pub const COUNT: usize = 40;
/// The index of the TARGETS glyph.
pub const TARGETS: usize = 15;

#[derive(Clone, Copy)]
enum Kind {
    Fill,
    Dim,
    Line,
    Cut,
}

struct Item {
    d: String,
    kind: Kind,
    width: f32,
    dash: Option<[f32; 2]>,
    alpha: f32,
    rot: f32,
}

impl Item {
    fn new(d: impl Into<String>, kind: Kind) -> Self {
        Self {
            d: d.into(),
            kind,
            width: 1.7,
            dash: None,
            alpha: 1.0,
            rot: 0.0,
        }
    }
    fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    fn dashed(mut self, on: f32, off: f32) -> Self {
        self.dash = Some([on, off]);
        self
    }
    fn alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }
    fn rot(mut self, degrees: f32) -> Self {
        self.rot = degrees;
        self
    }
}

fn fill(d: impl Into<String>) -> Item {
    Item::new(d, Kind::Fill)
}
fn dim(d: impl Into<String>) -> Item {
    Item::new(d, Kind::Dim).width(1.5)
}
fn line(d: impl Into<String>) -> Item {
    Item::new(d, Kind::Line)
}
fn cut(d: impl Into<String>) -> Item {
    Item::new(d, Kind::Cut)
}

fn circle(cx: f32, cy: f32, r: f32) -> String {
    format!(
        "M{} {} a{r} {r} 0 1 0 {} 0 a{r} {r} 0 1 0 {} 0z",
        cx - r,
        cy,
        2.0 * r,
        -2.0 * r
    )
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> String {
    format!(
        "M{} {} a{rx} {ry} 0 1 0 {} 0 a{rx} {ry} 0 1 0 {} 0z",
        cx - rx,
        cy,
        2.0 * rx,
        -2.0 * rx
    )
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> String {
    format!(
        "M{} {y} h{} a{r} {r} 0 0 1 {r} {r} v{} a{r} {r} 0 0 1 -{r} {r} h-{} a{r} {r} 0 0 1 -{r} -{r} v-{} a{r} {r} 0 0 1 {r} -{r}z",
        x + r,
        w - 2.0 * r,
        h - 2.0 * r,
        w - 2.0 * r,
        h - 2.0 * r
    )
}

const FRAME: &str = "M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16";

fn glyph(index: usize) -> Vec<Item> {
    match index {
        // View: an eye.
        0 => vec![
            dim("M2 12C5 7 8.3 5.2 12 5.2S19 7 22 12c-3 5-6.3 6.8-10 6.8S5 17 2 12z"),
            fill(circle(12.0, 12.0, 4.3)),
            cut(circle(12.0, 12.0, 1.8)),
            fill(circle(13.3, 10.7, 0.9)),
        ],
        // Status: a clipboard.
        1 => vec![
            dim(rrect(5.0, 4.0, 14.0, 17.0, 2.0)),
            fill(rrect(9.0, 2.4, 6.0, 3.6, 1.0)),
            line("M8.5 11h7M8.5 14.5h7M8.5 18h4"),
        ],
        // Map: a framed star chart.
        2 => vec![
            dim(rrect(3.0, 4.0, 18.0, 16.0, 2.0)),
            line("M8 9l8 1M16 10l-4.5 5.5M8 9l3.5 6.5").width(1.2),
            fill(circle(8.0, 9.0, 1.9)),
            fill(circle(16.0, 10.0, 1.5)),
            fill(circle(11.5, 15.5, 1.7)),
        ],
        // Comms: a handset.
        3 => vec![fill(
            "M6.4 3.5c-1.4 0-2.6 1.2-2.4 2.7C4.7 13.6 10.4 19.3 17.8 20c1.5.2 2.7-1 2.7-2.4v-2.3c0-.7-.5-1.3-1.2-1.5l-3.2-.8c-.6-.1-1.1.1-1.5.6l-1 1.3a11.5 11.5 0 0 1-4.5-4.5l1.3-1c.5-.4.7-.9.6-1.5L9.4 5C9.3 4.2 8.6 3.6 7.9 3.6z",
        )],
        // Ship: a swept craft.
        4 => vec![
            fill("M12 2.5l2.6 7 6.9 5.5v2.5l-7-2L12 21.5l-2.5-5.5-7 2V15.5L9.4 9.5z"),
            cut("M12 7.2l1.3 4.2h-2.6z"),
        ],
        // Front view: a frame and an arrow ahead.
        5 => vec![line(FRAME), fill("M12 7.5l4.2 5h-2.7V17h-3v-4.5H7.8z")],
        // Rear view: a frame and an arrow back.
        6 => vec![line(FRAME), fill("M12 16.5l4.2-5h-2.7V7h-3v4.5H7.8z")],
        // Turret: a dome with a barrel.
        7 => vec![
            dim("M5.5 18.5a6.5 6.5 0 0 1 13 0z"),
            fill("M10.8 2.8h2.4v9.5h-2.4z"),
            fill(rrect(4.0, 19.5, 16.0, 2.2, 1.1)),
        ],
        // External camera: a planet and its ring.
        8 => vec![
            dim(circle(12.0, 12.0, 5.0)),
            line(ellipse(12.0, 12.0, 10.0, 3.6)).rot(-25.0),
            fill(circle(19.5, 6.0, 1.7)),
        ],
        // Missile.
        9 => vec![
            fill("M12 1.8c2.2 2 3.2 4.4 3.2 7.2V16H8.8V9c0-2.8 1-5.2 3.2-7.2z").rot(45.0),
            dim("M8.8 12.5 5.5 17v3l3.3-2zM15.2 12.5 18.5 17v3l-3.3-2z").rot(45.0),
            fill("M10.2 17.5 12 22.4l1.8-4.9z").rot(45.0),
            cut(circle(12.0, 8.5, 1.5)).rot(45.0),
        ],
        // Combat: a reticle.
        10 => vec![
            line(circle(12.0, 12.0, 6.8)),
            line("M12 2.5v5M12 16.5v5M2.5 12h5M16.5 12h5"),
            fill(circle(12.0, 12.0, 2.2)),
        ],
        // Escape capsule.
        11 => vec![
            fill("M12 2.5c3.3 2.6 4.6 6 4.4 10l-1.2 4.3H8.8L7.6 12.5C7.4 8.5 8.7 5.1 12 2.5z"),
            cut(circle(12.0, 10.0, 2.0)),
            dim("M7.8 13.5 5 18v2h3zM16.2 13.5 19 18v2h-3z"),
            fill("M10.5 19h3L12 22.2z"),
        ],
        // Navigation: a compass.
        12 => vec![
            line(circle(12.0, 12.0, 8.8)),
            fill("M12 4.6l3.2 7.4H8.8z"),
            dim("M12 19.4 8.8 12h6.4z"),
            cut(circle(12.0, 12.0, 1.2)),
        ],
        // Text: a "?" in a frame.
        13 => vec![
            line(rrect(3.5, 3.5, 17.0, 17.0, 2.2)),
            line("M9.2 9.3c0-1.7 1.2-2.7 2.8-2.7s2.8 1 2.8 2.5c0 2.3-2.8 2.2-2.8 4.4"),
            fill(circle(12.0, 16.8, 1.3)),
        ],
        // Hyperspace: rings round a core.
        14 => vec![
            fill(circle(12.0, 12.0, 2.8)),
            line(circle(12.0, 12.0, 6.2)).dashed(5.0, 2.4),
            line(circle(12.0, 12.0, 9.8))
                .width(1.3)
                .dashed(2.0, 3.0)
                .alpha(0.55),
        ],
        // Targets: a list and a reticle.
        TARGETS => vec![
            line("M3 6.5h9M3 12h6M3 17.5h9"),
            line(circle(17.0, 12.0, 4.4)),
            fill(circle(17.0, 12.0, 1.5)),
            line("M17 5.8v2M17 16.2v2M10.8 12h1.8M21.2 12h.8"),
        ],
        // Galaxy and local system.
        16 => vec![line("M3 15c2-6 13-12 17-8 4 5-9 13-13 9-2-2 5-7 8-5"), fill(circle(12.0, 12.0, 1.6))],
        17 => vec![line(ellipse(12.0, 12.0, 9.0, 5.0)), fill(circle(12.0, 12.0, 2.5)), fill(circle(19.0, 9.0, 1.8))],
        18 => vec![line(circle(12.0, 12.0, 8.5)), fill(circle(12.0, 8.0, 1.2)), line("M12 11v5m-2 0h4")],
        19 => vec![line(rrect(3.0, 5.0, 18.0, 14.0, 1.5)), fill(circle(8.0, 9.0, 1.4)), line("M4 17l5-4 3 2 4-5 4 5")],
        20 => vec![line(rrect(2.0, 6.0, 20.0, 12.0, 1.0)), line("M6 8v8M10 8v8M14 8v8M18 8v8")],
        21 => vec![line("M2 9l10-6 10 6zM5 11v7M10 11v7M15 11v7M20 11v7M3 21h18")],
        22 | 23 => {
            let mut items = vec![line(circle(10.0, 10.0, 6.0)), line("M14.5 14.5l5 5M7.5 10h5")];
            if index == 22 {
                items.push(line("M10 7.5v5"));
            }
            items
        }
        // Equipment, commander, crew, passengers, cargo, contracts and mining.
        24 => vec![line("M4 7l8-4 8 4v10l-8 4-8-4zM4 7l8 5 8-5M12 12v9M8 5l8 5")],
        25 => vec![line(rrect(3.0, 5.0, 18.0, 14.0, 2.0)), line(circle(8.5, 10.0, 2.0)), line("M5.5 16c0-4 6-4 6 0M14 10h4m-4 4h4")],
        26 => vec![line(circle(12.0, 8.0, 2.5)), line("M7 19v-2c0-5 10-5 10 0v2M4 19v-3c0-2 1-3 3-3m10 0c2 0 3 1 3 3v3M5 7c-2 0-2 4 0 4m14-4c2 0 2 4 0 4")],
        27 => vec![line(circle(7.0, 6.0, 2.2)), line("M5 10l2 6h9v4h4m-9-10 1 4h6m-9 6h7M17 7h3v5h-3z")],
        28 => vec![line("M3 9h18v10H3zM8 9V5h8v4M3 13h18M9 12v3m6-3v3")],
        29 => vec![line("M6 3h9l3 3v14H6zM9 8h6m-6 4h6m-5 5 2 2 4-4")],
        30 => vec![line("M4 20l9-12m-8 0c6-6 13-5 16 3-5-3-9-4-16-3zM16 17l2-2 3 2-2 3z")],
        // Services, shipyard and back.
        31 => vec![line("M5 4h14M12 17V7m-5 5 5-5 5 5M8 20h8")],
        32 => vec![line("M3 20V8l9-5 9 5v12M7 20v-8h10v8m-7-2 2-4 2 4")],
        33 => vec![line(rrect(4.0, 4.0, 16.0, 16.0, 1.7)), line("M8 8h8m-8 4h8m-8 4h4")],
        34 => vec![line("M3 6h2l3 10h10l3-7H6"), fill(circle(9.0, 19.0, 1.4)), fill(circle(17.0, 19.0, 1.4))],
        35 => vec![line("M12 4v10m-4-6 4-4 4 4M4 15h5v4h6v-4h5")],
        36 => vec![line("M19 4l-4 4 1 3 4 1-4 3-4-1-6 6-3-3 6-6-1-4 3-4 1 4 3 1z")],
        37 => vec![line("M3 17l9-13 9 13-9-3zM6 20h12")],
        38 => vec![line("M12 3l7 3v6c0 5-7 9-7 9s-7-4-7-9V6zM12 7v8m-4-4h8")],
        _ => vec![line("M10 5l-6 6 6 6m-6-6h11c4 0 6 2 6 6")],
    }
}

fn path(d: &str) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    for segment in SimplifyingPathParser::from(d) {
        match segment.ok()? {
            SimplePathSegment::MoveTo { x, y } => builder.move_to(x as f32, y as f32),
            SimplePathSegment::LineTo { x, y } => builder.line_to(x as f32, y as f32),
            SimplePathSegment::Quadratic { x1, y1, x, y } => {
                builder.quad_to(x1 as f32, y1 as f32, x as f32, y as f32)
            }
            SimplePathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => builder.cubic_to(
                x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32,
            ),
            SimplePathSegment::ClosePath => builder.close(),
        }
    }
    builder.finish()
}

/// The coverage mask of glyph `index`, turned by `turn` degrees about its centre, as the key it
/// sits on is turned along the arc. The 24-unit grid fills `size` pixels; `pad` more pixels on
/// every side leave room for a glow, so the mask is `size + 2 * pad` square.
pub fn render(index: usize, size: u32, pad: u32, turn: f32) -> Vec<u8> {
    let size = size.max(2);
    let side = size + 2 * pad;
    let Some(mut pixmap) = Pixmap::new(side, side) else {
        return vec![0; (side * side) as usize];
    };
    let scale = size as f32 / 24.0;
    for item in glyph(index) {
        let Some(path) = path(&item.d) else {
            continue;
        };
        let transform = Transform::from_translate(pad as f32, pad as f32)
            .pre_concat(Transform::from_scale(scale, scale))
            .pre_concat(Transform::from_rotate_at(turn, 12.0, 12.0))
            .pre_concat(Transform::from_rotate_at(item.rot, 12.0, 12.0));
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let ink = (item.alpha * 255.0) as u8;
        match item.kind {
            Kind::Fill => {
                paint.set_color_rgba8(255, 255, 255, ink);
                pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
            Kind::Cut => {
                paint.blend_mode = BlendMode::Clear;
                pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
            Kind::Dim | Kind::Line => {
                if matches!(item.kind, Kind::Dim) {
                    paint.set_color_rgba8(255, 255, 255, 82);
                    pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
                }
                paint.set_color_rgba8(255, 255, 255, ink);
                let mut stroke = Stroke {
                    width: item.width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                if let Some([on, off]) = item.dash {
                    stroke.dash = StrokeDash::new(vec![on, off], 0.0);
                }
                pixmap.stroke_path(&path, &paint, &stroke, transform, None);
            }
        }
    }
    pixmap.data().chunks_exact(4).map(|px| px[3]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_has_ink_and_stays_inside_its_square() {
        for index in 0..COUNT {
            let mask = render(index, 48, 0, 0.0);
            assert_eq!(mask.len(), 48 * 48);
            let ink: u32 = mask.iter().map(|v| u32::from(*v)).sum();
            assert!(ink > 48 * 255 / 2, "glyph {index} is blank");
            // The border row is clear.
            assert!(mask[..48].iter().all(|v| *v == 0), "glyph {index} spills");
        }
    }

    #[test]
    fn turning_a_glyph_keeps_its_ink() {
        let flat: u32 = render(4, 48, 0, 0.0).iter().map(|v| u32::from(*v)).sum();
        let turned: u32 = render(4, 48, 0, 25.0).iter().map(|v| u32::from(*v)).sum();
        assert!(turned.abs_diff(flat) < flat / 10, "{flat} vs {turned}");
    }
}
