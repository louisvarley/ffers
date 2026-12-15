//! Where a settlement's traffic and drones are at a moment: each follows a
//! closed way laid out with the settlement, so nothing is simulated and a place
//! looks the same whenever it is seen at the same time.

use super::geometry::{distance, Point};

/// What a vehicle is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleKind {
    /// A private or passenger hover car.
    Car,
    /// A delivery van.
    Van,
    /// A freight hauler with a container.
    Freight,
    /// Police and security.
    Security,
    /// A farm or works machine.
    Utility,
}

/// One vehicle on one circuit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vehicle {
    pub circuit: u32,
    /// How far round it is at time 0, metres.
    pub offset: f64,
    /// Metres a second.
    pub speed: f64,
    /// How high its lane is above the ground under it, metres.
    pub height: f64,
    pub kind: VehicleKind,
    pub paint: u8,
}

/// A closed sky lane vehicles fly round: a ring, or out along one side of a
/// spoke and back along the other.
#[derive(Debug, Clone, PartialEq)]
pub struct Circuit {
    points: Vec<Point>,
    /// The distance round to each point; one more than the points, to close it.
    walked: Vec<f64>,
}

impl Circuit {
    pub(super) fn new(points: Vec<Point>) -> Option<Self> {
        if points.len() < 2 {
            return None;
        }
        let mut walked = vec![0.0];
        for i in 0..points.len() {
            let next = points[(i + 1) % points.len()];
            walked.push(walked[i] + distance(points[i], next));
        }
        (walked[points.len()] > 1.0).then_some(Self { points, walked })
    }

    pub fn length(&self) -> f64 {
        self.walked[self.points.len()]
    }

    fn on(&self, along: f64) -> Point {
        let along = along.rem_euclid(self.length());
        let i = self
            .walked
            .partition_point(|&w| w <= along)
            .clamp(1, self.points.len())
            - 1;
        let (a, b) = (self.points[i], self.points[(i + 1) % self.points.len()]);
        let share = (along - self.walked[i]) / (self.walked[i + 1] - self.walked[i]).max(1e-9);
        [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share]
    }

    /// The place `along` metres round, and the way it faces there (radians from
    /// east towards north), turning smoothly through the corners.
    pub fn at(&self, along: f64) -> (Point, f64) {
        let (before, after) = (self.on(along - 5.0), self.on(along + 5.0));
        let here = self.on(along);
        // Cut the corner a little.
        let at = [
            here[0] * 0.5 + (before[0] + after[0]) * 0.25,
            here[1] * 0.5 + (before[1] + after[1]) * 0.25,
        ];
        (at, (after[1] - before[1]).atan2(after[0] - before[0]))
    }
}

/// What a drone is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DroneKind {
    /// Watching a port, works or the streets.
    Security,
    /// Tending fields.
    Farm,
    /// Carrying small loads.
    Courier,
    /// Surveying a mine or a works.
    Survey,
}

/// A drone's round: it flies from stop to stop and hovers a while at each.
#[derive(Debug, Clone, PartialEq)]
pub struct Patrol {
    pub kind: DroneKind,
    /// East, height above the ground there, north.
    pub stops: Vec<[f64; 3]>,
    pub speed: f64,
    /// Seconds hovering at each stop.
    pub dwell: f64,
    /// Seconds ahead of the clock.
    pub offset: f64,
}

impl Patrol {
    fn leg(&self, i: usize) -> (f64, [f64; 3], [f64; 3]) {
        let (a, b) = (self.stops[i], self.stops[(i + 1) % self.stops.len()]);
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        (length / self.speed.max(0.1), a, b)
    }

    /// Its place at `time` seconds, the way it faces, and whether it is
    /// hovering.
    pub fn at(&self, time: f64) -> ([f64; 3], f64, bool) {
        let count = self.stops.len();
        let round: f64 = (0..count).map(|i| self.leg(i).0 + self.dwell).sum();
        let mut left = (time + self.offset).rem_euclid(round.max(1.0));
        for i in 0..count {
            let (flight, a, b) = self.leg(i);
            let heading = (b[2] - a[2]).atan2(b[0] - a[0]);
            if left < self.dwell {
                // Turning slowly to look about while it hovers.
                let (_, c, d) = self.leg((i + count - 1) % count);
                let from = (d[2] - c[2]).atan2(d[0] - c[0]);
                let turn = (heading - from + std::f64::consts::PI)
                    .rem_euclid(std::f64::consts::TAU)
                    - std::f64::consts::PI;
                let share = left / self.dwell.max(1e-9);
                let bob = (time * 1.7 + self.offset).sin() * 0.35;
                return ([a[0], a[1] + bob, a[2]], from + turn * share, true);
            }
            left -= self.dwell;
            if left < flight {
                let t = left / flight.max(1e-9);
                // Easing away and into each stop.
                let share = t * t * (3.0 - 2.0 * t);
                return (
                    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * share),
                    heading,
                    false,
                );
            }
            left -= flight;
        }
        (self.stops[0], 0.0, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circuit_closes_and_a_patrol_returns() {
        let circuit =
            Circuit::new(vec![[0.0, 0.0], [100.0, 0.0], [100.0, 50.0], [0.0, 50.0]]).unwrap();
        assert!((circuit.length() - 300.0).abs() < 1e-9);
        let (start, heading) = circuit.at(50.0);
        assert!(distance(start, [50.0, 0.0]) < 1e-9 && heading.abs() < 1e-9);
        assert!(distance(circuit.at(350.0).0, start) < 1e-9);
        assert!(distance(circuit.at(-250.0).0, start) < 1e-9);
        let patrol = Patrol {
            kind: DroneKind::Security,
            stops: vec![[0.0, 20.0, 0.0], [100.0, 20.0, 0.0]],
            speed: 10.0,
            dwell: 4.0,
            offset: 0.0,
        };
        assert!(patrol.at(1.0).2);
        let (half, _, hovering) = patrol.at(9.0);
        assert!(!hovering && (half[0] - 50.0).abs() < 1e-9);
        assert_eq!(patrol.at(9.0 + 28.0).0, half);
    }
}
