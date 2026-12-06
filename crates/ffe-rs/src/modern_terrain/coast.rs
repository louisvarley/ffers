//! Modern only: the land round a starport. The original's coarse height field
//! puts some ports (Sol's Paris, London and New York among them) a little below
//! its own sea line, which the near ground never shows as water. Modern draws
//! seas there, so round each port the drawn land is reclaimed, with an uneven
//! coast, and towns can be built on it.

use super::{difference, length, Point};

/// The reclaimed land reaches at least this far from a port, metres.
const NEAR: f64 = 7_500.0;
/// How much further its coast wanders.
const WANDER: f64 = 3_500.0;
/// Metres from the new coast for each unit of the shoreline field.
const PER_UNIT: f64 = 120.0;

/// The shoreline value (positive is land) at `point`, `shore` being the
/// planet's own, with the land round `ports` raised out of the sea. Points and
/// ports are in the body's rotating frame, metres.
pub fn reclaimed(shore: f32, point: Point, ports: &[Point]) -> f32 {
    ports.iter().fold(shore, |shore, &port| {
        // Compare along the ground: the point's height does not matter.
        let radius = length(port);
        let size = length(point).max(1.0e-9);
        let level = point.map(|v| v * radius / size);
        let offset = difference(level, port);
        let away = length(offset);
        if away > NEAR + WANDER + 32.0 * PER_UNIT {
            return shore;
        }
        // Bays and headlands, fixed to the planet.
        let wave = |scale: f64, axis: usize| (level[axis] / scale).sin();
        let wander = 0.5
            + 0.22 * (wave(1_900.0, 0) + wave(2_300.0, 1) + wave(2_900.0, 2)) / 3.0 * 1.5
            + 0.17 * (wave(610.0, 2) + wave(830.0, 0)) * 0.5;
        let reach = NEAR + WANDER * wander.clamp(0.0, 1.0);
        shore.max(((reach - away) / PER_UNIT).clamp(-32.0, 32.0) as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: [Point; 1] = [[0.0, 0.0, 6_000_000.0]];

    #[test]
    fn a_port_below_the_sea_line_stands_on_land_and_the_far_sea_stays() {
        for east in [0.0, 2_000.0, 5_000.0, 7_000.0] {
            assert!(
                reclaimed(-20.0, [east, 0.0, 6_000_000.0], &PORT) > 0.0,
                "{east}"
            );
        }
        assert_eq!(reclaimed(-20.0, [40_000.0, 0.0, 6_000_000.0], &PORT), -20.0);
        // Land is never taken away, near or far.
        assert_eq!(reclaimed(40.0, [100.0, 0.0, 6_000_000.0], &PORT), 40.0);
        assert_eq!(reclaimed(-4.0, [0.0, 0.0, 6_000_000.0], &[]), -4.0);
    }
}
