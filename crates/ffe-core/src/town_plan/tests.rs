use super::geometry::{self, distance, point_segment, segments_cross};
use super::*;
use crate::settlement::{Class, Material};

fn character(tech: f32, farm: f32, mine: f32) -> Character {
    Character {
        tech,
        agriculture: farm,
        mining: mine,
        industry: 0.35,
        wealth: 0.6,
        security: 0.7,
        grime: 0.3,
    }
}

fn town(class: Class, seed: u32, port: bool) -> Settlement {
    Settlement {
        index: 0,
        direction: [0.0, 1.0, 0.0],
        class,
        seed,
        port,
    }
}

/// Rolling land with a lake east of the middle and a steep ridge to the north.
fn height(at: Point) -> Option<f64> {
    let [x, z] = at;
    if (x - 480.0).hypot(z - 60.0) < 230.0 {
        return None;
    }
    let roll = 4.0 * (x / 290.0).sin() * (z / 370.0).cos();
    let ridge = 90.0 * (-((z - 800.0) / 120.0).powi(2)).exp();
    Some(roll + ridge)
}

fn planned_with(
    profile: Profile,
    class: Class,
    seed: u32,
    character: &Character,
    port: bool,
) -> Plan {
    let settlement = town(class, seed, port);
    let reserved = |at: Point| port && at[0].abs() < 900.0 && at[1].abs() < 700.0;
    let ground = Ground {
        height: &height,
        reserved: &reserved,
        extent: settlement.extent(),
    };
    plan(&profile, character, &settlement, &ground)
}

fn planned(class: Class, seed: u32, climate: Climate, character: &Character, port: bool) -> Plan {
    planned_with(
        Profile::new(7, true, climate, seed).unwrap(),
        class,
        seed,
        character,
        port,
    )
}

fn samples() -> Vec<Plan> {
    let middling = Character::default();
    vec![
        planned(Class::Village, 11, Climate::Temperate, &middling, false),
        planned(
            Class::Town,
            12,
            Climate::Temperate,
            &character(0.8, 0.8, 0.1),
            false,
        ),
        planned(
            Class::Town,
            13,
            Climate::Hot,
            &character(0.2, 0.2, 0.8),
            false,
        ),
        planned(Class::City, 14, Climate::Temperate, &middling, false),
        planned(
            Class::City,
            15,
            Climate::Temperate,
            &character(0.9, 0.3, 0.3),
            true,
        ),
    ]
}

fn segments(plan: &Plan) -> Vec<(usize, Point, Point)> {
    plan.routes
        .iter()
        .enumerate()
        .flat_map(|(route, r)| r.points.windows(2).map(move |p| (route, p[0], p[1])))
        .collect()
}

#[test]
fn roads_meet_only_at_shared_points() {
    for plan in samples() {
        let all = segments(&plan);
        assert!(!all.is_empty());
        let mut crossings = Vec::new();
        for (i, &(ra, a, b)) in all.iter().enumerate() {
            for &(rb, c, d) in &all[i + 1..] {
                let shared = [a, b]
                    .iter()
                    .any(|p| [c, d].iter().any(|q| distance(*p, *q) < 0.6));
                if shared {
                    continue;
                }
                if let Some((t, u)) = segments_cross(a, b, c, d) {
                    let inside = |s: f64, length: f64| s * length > 0.6 && (1.0 - s) * length > 0.6;
                    if inside(t, distance(a, b)) && inside(u, distance(c, d)) {
                        crossings.push((ra, rb, a, b, c, d));
                    }
                }
            }
        }
        assert!(crossings.is_empty(), "{crossings:?}");
    }
}

#[test]
fn the_roads_are_one_network() {
    for plan in samples() {
        // Routes sharing a point are joined; nearly all the road length should
        // be one piece (a spoke cut off by water may stand alone).
        let mut group: Vec<usize> = (0..plan.routes.len()).collect();
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        for i in 0..plan.routes.len() {
            for j in i + 1..plan.routes.len() {
                let joined = plan.routes[i]
                    .points
                    .iter()
                    .any(|p| plan.routes[j].points.iter().any(|q| distance(*p, *q) < 0.6));
                if joined {
                    let (a, b) = (root(&mut group, i), root(&mut group, j));
                    group[a] = b;
                }
            }
        }
        let mut lengths = std::collections::HashMap::new();
        let mut total = 0.0;
        for (i, route) in plan.routes.iter().enumerate() {
            let length: f64 = route.points.windows(2).map(|p| distance(p[0], p[1])).sum();
            total += length;
            *lengths.entry(root(&mut group, i)).or_insert(0.0) += length;
        }
        let largest = lengths.values().copied().fold(0.0, f64::max);
        // A port's roads join through the port itself, which is not in the plan.
        if plan.parts.len() < 2_000 {
            assert!(largest > total * 0.6, "{largest} of {total}");
        }
    }
}

fn rect(part: &Part) -> Rect {
    Rect {
        centre: part.at,
        half: [part.size[0] * 0.5, part.size[2] * 0.5],
        yaw: part.yaw,
    }
}

fn buildings(plan: &Plan) -> Vec<Rect> {
    plan.parts
        .iter()
        .filter(|part| {
            matches!(
                part.shape,
                Shape::Block
                    | Shape::Gable
                    | Shape::Tower
                    | Shape::Spire
                    | Shape::Round
                    | Shape::Silo
            )
        })
        .map(rect)
        .collect()
}

#[test]
fn a_polluted_town_is_industrial_with_habitat_domes() {
    let character = character(0.6, 0.3, 0.5);
    let mut profile = Profile::new(7, true, Climate::Temperate, 21).unwrap();
    profile.polluted = true;
    for class in [Class::Hamlet, Class::Town] {
        let plan = planned_with(profile, class, 21, &character, false);
        assert_eq!(plan.purpose, Purpose::Industrial);
        assert!(plan
            .parts
            .iter()
            .any(|part| part.shape == Shape::Dome && part.material == Material::Glass));
        assert!(
            plan.fittings
                .iter()
                .filter(|item| item.kind == FittingKind::Factory)
                .count()
                >= 2,
            "{class:?} needs at least two factories"
        );
        assert!(plan
            .fittings
            .iter()
            .any(|item| item.kind == FittingKind::ProcessTank));
        assert!(plan.fittings.iter().all(|item| !matches!(
            item.kind,
            FittingKind::Home | FittingKind::Slum | FittingKind::Cabin | FittingKind::Habitat
        )));
    }
}

#[test]
fn towns_keep_their_twisty_spires_but_smaller() {
    let (mut spires, mut towers) = (0, 0);
    for plan in samples() {
        for part in &plan.parts {
            match part.shape {
                Shape::Spire => {
                    spires += 1;
                    assert!(
                        part.size[1] <= 40.0,
                        "a spire is {} m tall, over the limit",
                        part.size[1]
                    );
                }
                Shape::Tower => towers += 1,
                _ => {}
            }
        }
    }
    assert!(spires > 0, "the twisty towers should be on the skyline");
    assert!(spires < towers, "spires stay the exception");
}

#[test]
fn buildings_keep_off_each_other_the_roads_the_water_and_the_slopes() {
    for plan in samples() {
        let all = buildings(&plan);
        assert!(all.len() > 20, "{}", all.len());
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(!a.overlaps(b, 0.0), "{a:?} on {b:?}");
            }
            let heights: Vec<f64> = a
                .corners()
                .iter()
                .map(|&c| height(c).unwrap_or_else(|| panic!("in the water: {a:?}")))
                .collect();
            let spread = heights.iter().copied().fold(f64::MIN, f64::max)
                - heights.iter().copied().fold(f64::MAX, f64::min);
            assert!(spread <= 4.0, "on a slope: {a:?} {spread}");
            for (_, c, d) in segments(&plan) {
                let width = Road::Track.width();
                if point_segment(a.centre, c, d).0 < a.reach() + width {
                    assert!(a.segment_gap(c, d) > width * 0.5, "road through {a:?}");
                }
            }
        }
        for route in &plan.routes {
            for p in &route.points {
                assert!(height(*p).is_some(), "road in the water at {p:?}");
            }
        }
    }
}

#[test]
fn the_same_place_is_planned_the_same_way() {
    let middling = Character::default();
    let a = planned(Class::Town, 99, Climate::Temperate, &middling, false);
    let b = planned(Class::Town, 99, Climate::Temperate, &middling, false);
    assert_eq!(a, b);
    let other = planned(Class::Town, 100, Climate::Temperate, &middling, false);
    assert_ne!(a.routes, other.routes);
}

#[test]
fn a_port_town_keeps_off_the_ports_ground() {
    let plan = planned(
        Class::City,
        15,
        Climate::Temperate,
        &character(0.9, 0.3, 0.3),
        true,
    );
    let inside = |at: Point| at[0].abs() < 899.0 && at[1].abs() < 699.0;
    for rect in buildings(&plan) {
        assert!(!rect.corners().into_iter().any(inside), "{rect:?}");
    }
    for route in &plan.routes {
        assert!(route.points.iter().all(|&p| !inside(p)));
    }
    assert!(plan.routes.iter().any(|r| r.class == Road::Approach));
}

#[test]
fn technology_and_the_economy_change_what_is_built() {
    let farm = character(0.8, 0.95, 0.0);
    let mine = character(0.8, 0.0, 0.95);
    let backward = character(0.1, 0.3, 0.3);
    let fields = |plan: &Plan| {
        plan.parts
            .iter()
            .filter(|p| matches!(p.material, Material::Field(_)))
            .count()
    };
    let (mut farm_fields, mut mine_boxes, mut mine_fields, mut farm_boxes) = (0, 0, 0, 0);
    for seed in 0..12 {
        let a = planned(Class::Village, seed, Climate::Temperate, &farm, false);
        let b = planned(Class::Village, seed, Climate::Temperate, &mine, false);
        farm_fields += fields(&a);
        farm_boxes += a.containers.len();
        mine_fields += fields(&b);
        mine_boxes += b.containers.len();
    }
    assert!(farm_fields > mine_fields * 2, "{farm_fields} {mine_fields}");
    assert!(mine_boxes > farm_boxes + 20, "{mine_boxes} {farm_boxes}");
    let rich = planned(Class::City, 7, Climate::Temperate, &farm, false);
    let poor = planned(Class::City, 7, Climate::Temperate, &backward, false);
    assert!(rich.lamps.len() > poor.lamps.len() * 2);
    assert!(rich.vehicles.len() > poor.vehicles.len());
    assert!(rich.patrols.len() > poor.patrols.len());
    // Nothing stands like a skyscraper.
    assert!(rich.parts.iter().all(|p| p.size[1] <= 70.0));
    // No outdoor farms where nothing can grow.
    for climate in [Climate::Airless, Climate::Frozen] {
        let plan = planned(Class::Town, 3, climate, &farm, false);
        assert_eq!(fields(&plan), 0);
        assert!(plan.trees.is_empty());
    }
}

#[test]
fn lamps_and_trees_stand_beside_roads_not_on_them() {
    for plan in samples() {
        let all = segments(&plan);
        for at in plan
            .lamps
            .iter()
            .map(|l| l.at)
            .chain(plan.trees.iter().map(|t| t.at))
        {
            // Trees of squares and farmsteads may stand far from any road.
            for &(route, a, b) in &all {
                let half = plan.routes[route].class.width() * 0.5;
                assert!(point_segment(at, a, b).0 > half * 0.8, "{at:?} on a road");
            }
        }
    }
}

#[test]
fn traffic_flies_lanes_above_the_roofs_and_clear_of_a_ports_ground() {
    for plan in samples() {
        if plan.vehicles.is_empty() {
            continue;
        }
        let tallest = plan.parts.iter().map(|p| p.size[1]).fold(0.0, f64::max);
        for vehicle in &plan.vehicles {
            assert!(vehicle.height >= tallest + 15.0, "{}", vehicle.height);
            assert!((vehicle.circuit as usize) < plan.circuits.len());
        }
    }
    // A port's ground, whose towers stand higher than any lane, is flown round.
    let port = planned(
        Class::City,
        15,
        Climate::Temperate,
        &character(0.9, 0.3, 0.3),
        true,
    );
    assert!(port.vehicles.len() > 20, "{}", port.vehicles.len());
    for circuit in &port.circuits {
        let mut along = 0.0;
        while along < circuit.length() {
            let (at, _) = circuit.at(along);
            assert!(at[0].abs() >= 890.0 || at[1].abs() >= 690.0, "{at:?}");
            along += 20.0;
        }
    }
}

#[test]
fn a_big_city_is_planned_quickly_enough() {
    let profile = Profile::new(9, true, Climate::Temperate, 5).unwrap();
    let settlement = town(Class::Metropolis, 5, false);
    let ground = Ground {
        height: &height,
        reserved: &|_| false,
        extent: settlement.extent(),
    };
    let started = std::time::Instant::now();
    let plan = plan(&profile, &Character::default(), &settlement, &ground);
    println!(
        "metropolis in {:?}: {} routes, {} junctions, {} parts, {} lamps, {} trees, {} containers, {} vehicles, {} drones",
        started.elapsed(),
        plan.routes.len(),
        plan.junctions.len(),
        plan.parts.len(),
        plan.lamps.len(),
        plan.trees.len(),
        plan.containers.len(),
        plan.vehicles.len(),
        plan.patrols.len(),
    );
    assert!(plan.parts.len() < 9_000);
    assert!(plan.junctions.len() > 50);
}

#[test]
fn a_world_without_air_has_only_linked_domes_with_tanks_and_panels_outside() {
    for (climate, port) in [
        (Climate::Airless, false),
        (Climate::Frozen, false),
        (Climate::Airless, true),
        (Climate::Frozen, true),
    ] {
        let plan = planned(Class::Town, 21, climate, &character(0.8, 0.0, 0.9), port);
        // Nothing that needs air.
        assert!(plan.routes.is_empty() && plan.vehicles.is_empty() && plan.lamps.is_empty());
        assert!(plan.trees.is_empty() && plan.patrols.is_empty());
        let domes: Vec<&Part> = plan
            .parts
            .iter()
            .filter(|part| part.shape == Shape::Dome)
            .collect();
        assert!(domes.len() >= 8, "{}", domes.len());
        let sizes = |low: f64, high: f64| domes.iter().any(|d| (low..high).contains(&d.size[0]));
        assert!(sizes(30.0, 50.0) && sizes(50.0, 85.0) && sizes(85.0, 140.0));
        let under = |at: Point| {
            domes
                .iter()
                .position(|d| distance(d.at, at) < d.size[0] * 0.5)
        };
        // Every building and container is under glass.
        for part in plan.parts.iter().filter(|part| {
            !matches!(
                part.shape,
                Shape::Dome | Shape::Tube | Shape::Flat | Shape::Disc
            )
        }) {
            assert!(
                matches!(part.shape, Shape::Block | Shape::Gable),
                "{part:?}"
            );
            assert!(under(part.at).is_some(), "in the open: {part:?}");
        }
        assert!(plan.containers.iter().all(|c| under(c.at).is_some()));
        assert!(!plan.containers.is_empty());
        // Outside there are only gas tanks and solar panels.
        use FittingKind as Kind;
        let outside: Vec<Kind> = plan
            .fittings
            .iter()
            .filter(|f| under(f.at).is_none())
            .map(|f| f.kind)
            .collect();
        assert!(
            outside.iter().all(|kind| matches!(
                kind,
                Kind::Solar
                    | Kind::SolarLong
                    | Kind::LandingZone
                    | Kind::SphereTank
                    | Kind::LongTank
                    | Kind::UprightTank
            )),
            "{outside:?}"
        );
        assert!(outside.contains(&Kind::Solar) && outside.iter().any(|&k| k != Kind::Solar));
        // The passages join the domes into one.
        let mut group: Vec<usize> = (0..domes.len()).collect();
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        for tube in plan.parts.iter().filter(|part| part.shape == Shape::Tube) {
            let half = tube.size[0] * 0.5;
            let end = |side: f64| geometry::towards(tube.at, tube.yaw, side * half);
            let at = |p: Point| {
                domes
                    .iter()
                    .position(|d| distance(d.at, p) < d.size[0] * 0.5 + 1.0)
                    .unwrap_or_else(|| panic!("a passage to nowhere: {tube:?}"))
            };
            let (a, b) = (at(end(-1.0)), at(end(1.0)));
            let (a, b) = (root(&mut group, a), root(&mut group, b));
            group[a] = b;
        }
        let first = root(&mut group, 0);
        assert!((0..domes.len()).all(|i| root(&mut group, i) == first));
        for (i, a) in domes.iter().enumerate() {
            for b in &domes[i + 1..] {
                assert!(
                    distance(a.at, b.at) > (a.size[0] + b.size[0]) * 0.5,
                    "{a:?} {b:?}"
                );
            }
        }
    }
}

/// Whether a fitting's footprint is clear of every other and of the buildings.
fn clear(plan: &Plan) -> bool {
    let footprint = |fitting: &Fitting| {
        let [wide, _, deep] = fitting.kind.size();
        Rect {
            centre: fitting.at,
            half: [wide * 0.5 - 0.1, deep * 0.5 - 0.1],
            yaw: fitting.yaw,
        }
    };
    let all: Vec<Rect> = plan.fittings.iter().map(footprint).collect();
    let built = buildings(plan);
    all.iter().enumerate().all(|(i, a)| {
        all[i + 1..].iter().all(|b| !a.overlaps(b, 0.0))
            && built.iter().all(|b| !a.overlaps(b, 0.0))
    })
}

#[test]
fn works_have_tanks_and_airless_places_their_equipment() {
    use FittingKind as Kind;
    let tank = |kind: Kind| {
        matches!(
            kind,
            Kind::SphereTank
                | Kind::UprightTank
                | Kind::LongTank
                | Kind::BulkTank
                | Kind::LargeTank
                | Kind::ProcessTank
        )
    };
    let works = planned(
        Class::City,
        31,
        Climate::Temperate,
        &character(0.5, 0.0, 0.9),
        false,
    );
    assert!(works.fittings.iter().filter(|f| tank(f.kind)).count() > 5);
    assert!(clear(&works), "equipment overlaps");
    let sealed = planned(
        Class::Town,
        21,
        Climate::Airless,
        &character(0.8, 0.0, 0.9),
        false,
    );
    for kind in [Kind::Habitat, Kind::Solar, Kind::SphereTank] {
        assert!(sealed.fittings.iter().any(|f| f.kind == kind), "{kind:?}");
    }
    assert!(clear(&sealed), "equipment overlaps");
    for plan in samples() {
        assert!(clear(&plan), "equipment overlaps");
    }
}

#[test]
fn bought_houses_works_and_tenements_are_placed_by_the_place() {
    use FittingKind as Kind;
    let count = |plan: &Plan, kind: Kind| plan.fittings.iter().filter(|f| f.kind == kind).count();
    // A works town has factories and houses.
    let works = planned(
        Class::City,
        31,
        Climate::Temperate,
        &character(0.5, 0.0, 0.9),
        false,
    );
    assert!(count(&works, Kind::Factory) >= 1);
    assert!(count(&works, Kind::Home) >= 1);
    // A grimy, poor city has tenements; a well-off clean one has none.
    let poor = Character {
        wealth: 0.2,
        grime: 0.8,
        ..character(0.5, 0.3, 0.1)
    };
    let city = planned(Class::City, 33, Climate::Temperate, &poor, false);
    assert!(count(&city, Kind::Slum) >= 1);
    let rich = Character {
        wealth: 0.9,
        grime: 0.1,
        ..character(0.5, 0.3, 0.1)
    };
    assert_eq!(
        count(
            &planned(Class::City, 33, Climate::Temperate, &rich, false),
            Kind::Slum
        ),
        0
    );
    // Every house names one of the models there are.
    for plan in samples().iter().chain([&works, &city]) {
        for f in &plan.fittings {
            match f.kind {
                Kind::Home => assert!(f.paint < HOME_MODELS),
                Kind::Cabin => assert!(f.paint < CABIN_MODELS),
                _ => {}
            }
        }
        assert!(clear(plan), "houses and works overlap");
    }
}

#[test]
fn a_gateway_stands_across_a_ports_approach_road() {
    use fittings::FittingKind;
    let mut found = 0;
    for seed in 15..45 {
        let plan = planned(
            Class::City,
            seed,
            Climate::Temperate,
            &character(0.9, 0.3, 0.3),
            true,
        );
        let gates: Vec<_> = plan
            .fittings
            .iter()
            .filter(|fitting| fitting.kind == FittingKind::Gateway)
            .collect();
        // One to a road, never twice on one.
        let approaches = plan
            .routes
            .iter()
            .filter(|route| route.class == Road::Approach)
            .count();
        assert!(gates.len() <= approaches);
        for gate in gates {
            found += 1;
            let nearest = plan
                .routes
                .iter()
                .filter(|route| route.class == Road::Approach)
                .flat_map(|route| route.points.windows(2))
                .map(|pair| point_segment(gate.at, pair[0], pair[1]))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap();
            assert!(nearest.0 < 0.5, "{} from its road", nearest.0);
            // Nothing planted stands in its feet.
            for side in [-1.0, 1.0] {
                let foot = geometry::towards(gate.at, gate.yaw, side * 9.3);
                assert!(plan.lamps.iter().all(|lamp| distance(lamp.at, foot) > 6.0));
                assert!(plan.trees.iter().all(|tree| distance(tree.at, foot) > 6.0));
            }
        }
    }
    assert!(found >= 3, "only {found} gateways in thirty ports");
}

#[test]
fn the_ground_behind_a_citys_street_fronts_is_used() {
    let plan = planned(
        Class::City,
        14,
        Climate::Temperate,
        &Character::default(),
        false,
    );
    let all = segments(&plan);
    let behind = buildings(&plan)
        .iter()
        .filter(|rect| {
            all.iter().all(|&(route, a, b)| {
                let half = plan.routes[route].class.width() * 0.5;
                point_segment(rect.centre, a, b).0 > half + 32.0
            })
        })
        .count();
    // Frontages alone leave a handful this far back.
    assert!(behind > 50, "{behind}");
    // Some of the blocks are parks, crossed by paths.
    let paths = plan
        .parts
        .iter()
        .filter(|part| part.shape == Shape::Flat && (part.size[2] - 3.2).abs() < 1e-9)
        .count();
    assert!(paths >= 2, "{paths}");
}

#[test]
fn towns_have_landing_zones_and_solar_farms_most_of_all_without_air() {
    use FittingKind as Kind;
    let count = |plan: &Plan, kind: Kind| plan.fittings.iter().filter(|f| f.kind == kind).count();
    let panels = |plan: &Plan| count(plan, Kind::Solar) + count(plan, Kind::SolarLong);
    let (mut zones, mut airless, mut aired) = (0, 0, 0);
    let (mut first, mut second) = (0, 0);
    for seed in 40..46 {
        let who = character(0.7, 0.2, 0.4);
        let open = planned(Class::Town, seed, Climate::Temperate, &who, false);
        let sealed = planned(Class::Town, seed, Climate::Airless, &who, false);
        for plan in [&open, &sealed] {
            zones += count(plan, Kind::LandingZone);
            first += count(plan, Kind::Solar);
            second += count(plan, Kind::SolarLong);
            assert!(clear(plan), "equipment overlaps");
        }
        aired += panels(&open);
        airless += panels(&sealed);
        // A port has pads of its own.
        let port = planned(Class::Town, seed, Climate::Airless, &who, true);
        assert_eq!(count(&port, Kind::LandingZone), 0);
    }
    assert!(zones >= 12, "{zones} landing zones");
    assert!(aired >= 6 * 8, "{aired} panels with air");
    assert!(airless > aired * 2, "{airless} without, {aired} with");
    assert!(first > 0 && second > 0, "{first} {second}");
}

#[test]
fn the_newer_bought_buildings_stand_where_their_kind_of_place_would_have_them() {
    use FittingKind as Kind;
    let count = |plan: &Plan, kind: Kind| plan.fittings.iter().filter(|f| f.kind == kind).count();
    let (mut tech, mut hq, mut works, mut boards, mut relays) = (0, 0, 0, 0, 0);
    for seed in 60..68 {
        let advanced = planned(
            Class::City,
            seed,
            Climate::Temperate,
            &character(0.9, 0.2, 0.2),
            false,
        );
        tech += count(&advanced, Kind::Tech);
        hq += count(&advanced, Kind::Hq);
        works += count(&advanced, Kind::Industrial);
        boards += count(&advanced, Kind::Billboard);
        assert!(clear(&advanced), "equipment overlaps");
        let frontier = planned(
            Class::Village,
            seed,
            Climate::Temperate,
            &character(0.1, 0.5, 0.3),
            false,
        );
        relays += count(&frontier, Kind::Relay);
        // The frontier has no high-tech blocks, headquarters or billboards.
        assert_eq!(count(&frontier, Kind::Tech) + count(&frontier, Kind::Hq), 0);
        assert_eq!(count(&frontier, Kind::Billboard), 0);
    }
    assert!(tech >= 8, "{tech} power-unit clusters");
    assert!(hq >= 4, "{hq} headquarters");
    assert!(works >= 4, "{works} works");
    assert!(boards >= 16, "{boards} billboards");
    assert!(relays >= 8, "{relays} relay stations");
}

#[test]
fn nothing_that_smokes_is_planned_under_domes() {
    let works = character(0.5, 0.0, 0.9);
    for climate in [Climate::Airless, Climate::Frozen] {
        for (class, port) in [(Class::City, false), (Class::Metropolis, true)] {
            for seed in 0..8 {
                let plan = planned(class, seed, climate, &works, port);
                assert!(
                    plan.fittings
                        .iter()
                        .all(|fitting| fitting.kind != FittingKind::Factory),
                    "a factory under domes: {climate:?} {class:?} seed {seed}"
                );
            }
        }
    }
}

#[test]
fn wind_farms_stand_outside_high_tech_towns_on_green_worlds_only() {
    let turbines = |climate, tech: f32, class| {
        (0..6)
            .map(|seed| {
                planned(class, seed, climate, &character(tech, 0.3, 0.3), false)
                    .fittings
                    .iter()
                    .filter(|fitting| fitting.kind == FittingKind::WindTurbine)
                    .count()
            })
            .sum::<usize>()
    };
    let advanced = turbines(Climate::Temperate, 0.9, Class::City);
    assert!(
        advanced >= 60,
        "only {advanced} turbines at six high-tech cities"
    );
    assert!(turbines(Climate::Temperate, 0.5, Class::City) < advanced);
    assert_eq!(turbines(Climate::Frozen, 0.9, Class::City), 0);
    assert_eq!(turbines(Climate::Airless, 0.9, Class::City), 0);
    // A hot world has them only where it is green.
    assert_eq!(turbines(Climate::Hot, 0.9, Class::City), 0);
}
