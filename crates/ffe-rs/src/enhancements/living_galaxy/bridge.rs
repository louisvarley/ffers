//! The living galaxy in the player's system: identities become ships
//! (`NpcShip::life`), ships report back to their identities, and the
//! director's conflicts, reactions and radio play out with real ships.
//!
//! Mission protection: the bridge only ever changes ships that carry a
//! `life` link. The original's traffic, mission-script ships, contract
//! targets and their escorts are never chosen, retargeted or removed.

use super::{
    Cargo, Director, EventKind, Identity, Location, Profession, Reach, Settings, SystemInfo, World,
    DAY, DENSITY, MAX_ROSTER, MAX_SHIPS,
};
use crate::navigation::{self, Kind, Navigator};
use ffe_content::VerifiedCache;
use ffe_core::npc::{self, LifeLink, LifeReason, NpcShip, Role, State};
use ffe_core::object_record::HyperspaceWords;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The game's view of the galaxy for the director, memoised (the cache's
/// lookups are cheap, but the director asks a lot).
#[derive(Default)]
pub struct Memo {
    neighbours: HashMap<(u32, u32), Vec<(u32, f64)>>,
    info: HashMap<u32, SystemInfo>,
    names: HashMap<u32, String>,
}

pub struct CacheWorld<'a> {
    pub cache: &'a VerifiedCache,
    pub memo: &'a mut Memo,
}

/// What a linked ship reports back to its identity each frame: its id, its
/// identity, state, hull fraction, last attacker, jump words and position.
type Report = (u32, u64, State, f64, Option<u32>, HyperspaceWords, [i64; 3]);

impl World for CacheWorld<'_> {
    fn info(&mut self, code: u32) -> SystemInfo {
        if let Some(info) = self.memo.info.get(&code) {
            return *info;
        }
        let info = self
            .cache
            .asset("base:world/system-tables")
            .and_then(|bytes| ffe_core::galaxy::Tables::new(bytes).ok())
            .map(|tables| {
                let market = tables.market(code);
                SystemInfo {
                    inhabited: market.population > 0,
                    population: market.population,
                    danger: market.danger,
                    allegiance: (tables.details(code).allegiance >> 6) as u8,
                }
            })
            .unwrap_or_default();
        self.memo.info.insert(code, info);
        info
    }

    fn neighbours(&mut self, code: u32, reach: f64) -> Vec<(u32, f64)> {
        let key = (code, reach.round() as u32);
        if let Some(list) = self.memo.neighbours.get(&key) {
            return list.clone();
        }
        let list = navigation::inhabited_neighbours(self.cache, code, reach);
        self.memo.neighbours.insert(key, list.clone());
        list
    }

    fn person(&mut self, seed: u32) -> String {
        self.generate(ffe_core::names::kind::FIRST_OR_FULL, seed)
            .unwrap_or_else(|| format!("Commander {}", seed % 1000))
    }

    fn registration(&mut self, seed: u32) -> String {
        self.generate(ffe_core::names::kind::SHIP, seed)
            .unwrap_or_else(|| format!("LG-{:03}", seed % 1000))
    }

    fn name(&mut self, code: u32) -> String {
        if let Some(name) = self.memo.names.get(&code) {
            return name.clone();
        }
        let name = navigation::system_name(self.cache, code)
            .unwrap_or_else(|| "an unknown system".to_owned());
        self.memo.names.insert(code, name.clone());
        name
    }
}

impl CacheWorld<'_> {
    fn generate(&self, kind: u32, seed: u32) -> Option<String> {
        let names = ffe_core::names::Names::new(self.cache.asset("base:text/names")?).ok()?;
        let bytes = names.generate(kind, seed)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        let text = crate::modern::text(&bytes[..end]);
        (!text.trim().is_empty()).then(|| text.trim().to_owned())
    }
}

/// What the bridge needs to know about the player this frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerView {
    pub position: [i64; 3],
    /// Metres per second.
    pub speed: f64,
    pub cargo_tonnes: u32,
    pub illegal_tonnes: u32,
    /// Docked, landed or in a docking/launch sequence: nobody hails or fines.
    pub sheltered: bool,
}

/// A pirate's demand on the player, waiting for the jettison or the deadline.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Demand {
    pirate: u64,
    deadline: f64,
    tonnes: u32,
}

/// A police inspection of the player.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Inspection {
    police: u64,
    deadline: f64,
}

/// A distress call: the victim's identity, the attacking ship and when.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Distress {
    victim: u64,
    attacker: u32,
    when: f64,
    answered: bool,
}

/// The living galaxy in the running game.
pub struct Living {
    pub director: Director,
    memo: Memo,
    system: Option<u32>,
    last_tick: f64,
    /// The identities active last tick: (identity, docked, seconds of dock left).
    snapshot: Vec<(u64, bool, f64)>,
    demands: Vec<Demand>,
    inspections: Vec<Inspection>,
    distress: Vec<Distress>,
    /// Identities that hailed the player this visit.
    hailed: BTreeSet<u64>,
    /// Identities the player has shot this visit.
    wronged: BTreeSet<u64>,
    /// Navy pairs warned this visit, with when.
    warned: BTreeMap<(u64, u64), f64>,
    visited_surface_ports: BTreeSet<usize>,
}

/// Seconds between the bridge's ticks (game time).
const TICK: f64 = 1.0;
/// Metres to millimetres.
const KM: f64 = 1.0e6;

#[cfg(test)]
mod surface_tests {
    use super::*;

    #[test]
    #[ignore = "needs the locally verified game cache"]
    fn surface_ships_use_real_pads_launch_and_radio_the_current_port() {
        let cache = ffe_content::read(
            &std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap(),
        )
        .unwrap();
        let mut nav = Navigator::new_game(&cache, 0).unwrap();
        nav.relocate_docked(&cache, 44341016).unwrap();
        let london = nav
            .bodies
            .iter()
            .position(|body| body.name == "London")
            .unwrap();
        nav.dock(london);
        nav.surface_bay_reserve = 1;
        let settings = Settings {
            enabled: true,
            persistent: false,
            conflict: false,
            radio: true,
        };
        let mut living = Living::seeded(&nav);
        let player = PlayerView {
            position: nav.precise_pad_point(london, 0).unwrap(),
            sheltered: true,
            ..PlayerView::default()
        };
        nav.spawn_traffic(&cache, player.position, [0.0, 0.0, 1.0]);
        living.frame(&mut nav, &cache, settings, 1.0, player);
        let protected = |nav: &mut Navigator| {
            let port = nav.starport(london);
            port.free_bays() + usize::from(port.bay_of(navigation::PLAYER).is_some())
        };
        assert_eq!(
            protected(&mut nav),
            1,
            "{} ships, {} identities, visited {:?}",
            nav.ships.len(),
            living.director.roster.len(),
            living.visited_surface_ports
        );
        assert!(nav
            .ships
            .iter()
            .any(|ship| ship.station == Some(london) && nav.parked_surface_npc(ship).is_some()));
        let mut departure = false;
        let mut clearance = None;
        for _ in 0..1_800 {
            nav.clock += 0.25;
            nav.tick_traffic(16, 0.25);
            nav.tick_ships(0.25, 16, player.position, 0);
            let lines = living.frame(&mut nav, &cache, settings, 0.25, player);
            for exchange in lines.windows(2) {
                if exchange[0].starts_with("This is ") {
                    assert!(exchange[0].ends_with(" at London."), "{exchange:?}");
                    assert!(
                        exchange[1].contains("this is London Control."),
                        "{exchange:?}"
                    );
                }
                if exchange[1].contains("Launch permission granted.") {
                    assert!(exchange[0].contains("requesting launch permission"));
                    departure = true;
                }
                if let Some(pad) = exchange[1]
                    .split_once("Proceed to pad ")
                    .and_then(|(_, pad)| pad.trim_end_matches('.').parse::<u16>().ok())
                {
                    assert!(exchange[0].contains("requesting docking permission"));
                    let approaching = nav
                        .ships
                        .iter()
                        .find(|ship| {
                            ship.station == Some(london)
                                && ship.state == State::Approach
                                && ship.bay == Some(pad - 1)
                        })
                        .expect("the announced pad belongs to the approaching ship");
                    clearance = Some((approaching.id, pad - 1));
                }
            }
            assert!(protected(&mut nav) >= 1);
            if departure
                && clearance.is_some_and(|(id, bay)| {
                    nav.ships.iter().any(|ship| {
                        ship.id == id && ship.state == State::Docked && ship.bay == Some(bay)
                    })
                })
            {
                break;
            }
        }
        assert!(departure, "a parked ship obtained launch permission");
        let (id, bay) = clearance.expect("a ship obtained landing permission");
        assert!(
            nav.ships.iter().any(|ship| {
                ship.id == id && ship.state == State::Docked && ship.bay == Some(bay)
            }),
            "ship {id} landed on the pad announced by Control"
        );
        nav.surface_bay_reserve = 2;
        for _ in 0..480 {
            nav.clock += 0.25;
            nav.tick_traffic(16, 0.25);
            nav.tick_ships(0.25, 16, player.position, 0);
            living.frame(&mut nav, &cache, settings, 0.25, player);
        }
        assert!(protected(&mut nav) >= 2);
        let here = nav.current_system_code();
        let freighter = living.director.create(
            Profession::Freighter,
            here,
            Location::Present {
                system: here,
                until: nav.clock + 100.0,
                docked: true,
            },
            &mut Living::world(&mut living.memo, &cache),
        );
        let identity = living.director.get(freighter).unwrap();
        assert!(Living::civilian_place(&nav, &[london], identity).is_none());
        assert!(
            Living::civilian_place(&nav, &Living::places(&nav), identity)
                .is_none_or(|place| nav.bodies[place].kind == Kind::Station)
        );
    }
}

impl Living {
    pub fn new(director: Director) -> Self {
        Self {
            director,
            memo: Memo::default(),
            system: None,
            last_tick: f64::NEG_INFINITY,
            snapshot: Vec::new(),
            demands: Vec::new(),
            inspections: Vec::new(),
            distress: Vec::new(),
            hailed: BTreeSet::new(),
            wronged: BTreeSet::new(),
            warned: BTreeMap::new(),
            visited_surface_ports: BTreeSet::new(),
        }
    }

    /// A fresh galaxy for a game whose navigator is `nav` (seeded from the
    /// start system and clock, so a new game is the same galaxy each time).
    pub fn seeded(nav: &Navigator) -> Self {
        let seed = nav.current_system_code() ^ (nav.start_clock as u32).rotate_left(5);
        Self::new(Director::new(seed, nav.clock))
    }

    fn world<'a>(memo: &'a mut Memo, cache: &'a VerifiedCache) -> CacheWorld<'a> {
        CacheWorld { cache, memo }
    }

    /// One frame. Returns the radio lines to post when the radio is enabled.
    pub fn frame(
        &mut self,
        nav: &mut Navigator,
        cache: &VerifiedCache,
        settings: Settings,
        real_seconds: f64,
        player: PlayerView,
    ) -> Vec<String> {
        self.director.radio.now += real_seconds.max(0.0);
        let mut radio = Vec::new();
        if nav.transit.is_some() || !nav.traffic_spawned() {
            return radio;
        }
        let here = nav.current_system_code();
        let now = nav.clock;
        if self.system != Some(here) {
            if let Some(old) = self.system {
                self.leave(old, now);
            }
            self.system = Some(here);
            self.hailed.clear();
            self.wronged.clear();
            self.warned.clear();
            self.demands.clear();
            self.inspections.clear();
            self.distress.clear();
            self.visited_surface_ports.clear();
            let mut world = Self::world(&mut self.memo, cache);
            self.director.populate(here, now, DENSITY, &mut world);
            self.surface_traffic(nav, cache, player.position);
            self.enter(nav, cache);
            self.last_tick = now;
        }
        self.director.radio.listen(player.position);
        for (station, exchange) in std::mem::take(&mut nav.surface_atc) {
            if settings.radio && nav.docked.or_else(|| nav.landed_body()) == Some(station) {
                radio.extend(exchange);
            }
        }
        if now < self.last_tick {
            // A load went back in time: start ticking afresh.
            self.last_tick = now;
        }
        if now - self.last_tick < TICK {
            return radio;
        }
        self.last_tick = now;
        {
            let mut world = Self::world(&mut self.memo, cache);
            self.director.advance(now, here, &mut world);
            self.director.populate(here, now, DENSITY, &mut world);
        }
        // Who can hear whom this tick: the player and every living ship.
        self.director.radio.listen(player.position);
        for ship in nav.ships.iter().filter(|ship| ship.alive()) {
            if let Some(life) = ship.life {
                self.director.radio.place(life.identity, ship.position);
            }
        }
        self.arrivals(nav, cache, &mut radio);
        self.reconcile(nav, cache, &mut radio);
        self.surface_traffic(nav, cache, player.position);
        if settings.conflict {
            self.conflict(nav, cache, player, &mut radio);
        }
        self.snapshot =
            nav.ships
                .iter()
                .filter_map(|ship| {
                    let life = ship.life?;
                    let active = self.director.get(life.identity).is_some_and(|identity| {
                        matches!(identity.location, Location::Active { .. })
                    });
                    active.then(|| (life.identity, ship.state == State::Docked, ship.dock_timer))
                })
                .collect();
        if settings.radio {
            radio
        } else {
            Vec::new()
        }
    }

    /// The player left `old`: its active identities carry on there without
    /// the player (docked ones stay docked for their time left).
    fn leave(&mut self, old: u32, now: f64) {
        for (id, docked, left) in std::mem::take(&mut self.snapshot) {
            if let Some(identity) = self.director.get_mut(id) {
                if matches!(identity.location, Location::Active { .. }) {
                    identity.location = Location::Present {
                        system: old,
                        until: now
                            + if docked {
                                left.max(600.0)
                            } else {
                                2.0 * 3600.0
                            },
                        docked: docked || identity.profession.civilian(),
                    };
                }
            }
        }
    }

    /// The places (stations and starports) of the system, by body index.
    fn places(nav: &Navigator) -> Vec<usize> {
        (0..nav.bodies.len())
            .filter(|index| nav.bodies[*index].kind.is_place())
            .collect()
    }

    fn civilian_place(nav: &Navigator, places: &[usize], identity: &Identity) -> Option<usize> {
        let needs_orbit = nav.surface_bay_reserve != 0
            && (matches!(
                identity.profession,
                Profession::Freighter | Profession::Liner
            ) || npc::SHIP_TYPES[0xf].contains(&identity.model));
        if !needs_orbit {
            return places
                .get((identity.id as usize) % places.len().max(1))
                .copied();
        }
        let stations: Vec<_> = places
            .iter()
            .copied()
            .filter(|&index| nav.bodies[index].kind == Kind::Station)
            .collect();
        stations
            .get((identity.id as usize) % stations.len().max(1))
            .copied()
    }

    fn surface_traffic(&mut self, nav: &mut Navigator, cache: &VerifiedCache, player: [i64; 3]) {
        if nav.surface_bay_reserve == 0 {
            return;
        }
        nav.reconcile_surface_reserve();
        // Fill the port the player can observe before spending slots on distant traffic.
        let Some((index, body)) = nav
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| body.kind == Kind::Starport)
            .filter(|(_, body)| navigation::distance(body.position, player) <= super::RADIO_LOCAL)
            .min_by(|(_, a), (_, b)| {
                navigation::distance(a.position, player)
                    .total_cmp(&navigation::distance(b.position, player))
            })
        else {
            return;
        };
        let anchor = body.position;
        let Some(approach) = nav.starport_approach_point(index) else {
            return;
        };
        let first_visit = self.visited_surface_ports.insert(index);
        if first_visit {
            nav.stagger_surface_departures(index);
        }
        let room = Self::room(nav);
        let vacant = nav.surface_bays_available(index).min(room);
        if vacant == 0 {
            return;
        }
        if !first_visit
            && nav.ships.iter().any(|ship| {
                ship.station == Some(index)
                    && matches!(
                        ship.state,
                        State::Transit | State::Approach | State::Launch | State::Depart
                    )
                    && navigation::distance(ship.position, anchor) < 20.0 * KM
            })
        {
            return;
        }
        let here = nav.current_system_code();
        let now = nav.clock;
        let mut batch = Vec::new();
        for ordinal in 0..if first_visit { vacant } else { 1 } {
            let present = self.director.roster.iter().find(|identity| {
                identity.profession == Profession::Trader
                    && matches!(identity.location, Location::Present { system, .. } if system == here)
            }).map(|identity| identity.id);
            let id = if let Some(id) = present {
                id
            } else if self.director.roster.len() < MAX_ROSTER {
                self.director.create(
                    Profession::Trader,
                    here,
                    Location::Present {
                        system: here,
                        until: now + 300.0,
                        docked: first_visit,
                    },
                    &mut Self::world(&mut self.memo, cache),
                )
            } else {
                break;
            };
            let dwell = 45.0 + 32.0 * ordinal as f64 + (id % 25) as f64;
            let (reason, position) = if first_visit {
                (LifeReason::Docked, anchor)
            } else {
                (LifeReason::Arrival, approach)
            };
            if let Some(mut ship) = self.ship_for(
                cache,
                id,
                reason,
                position,
                anchor,
                Some(index),
                dwell,
                here,
            ) {
                if let Some(life) = ship.life.as_mut() {
                    life.reason = LifeReason::SurfaceService;
                }
                if let Some(identity) = self.director.get_mut(id) {
                    identity.spawn_reason = Some(LifeReason::SurfaceService);
                }
                batch.push(ship);
            }
        }
        nav.add_living_ships(batch);
        self.release_unplaced(nav, now);
    }

    /// How many more ships the cap allows.
    fn room(nav: &Navigator) -> usize {
        let alive = nav.ships.iter().filter(|ship| ship.alive()).count();
        MAX_SHIPS.saturating_sub(alive)
    }

    /// A point `distance` mm from `centre` in a direction from `seed`.
    fn around(centre: [i64; 3], seed: u32, distance: f64) -> [i64; 3] {
        let a = f64::from(seed & 0xffff) / 65_536.0 * std::f64::consts::TAU;
        let b = (f64::from(seed >> 16) / 65_536.0 - 0.5) * 0.8;
        [
            centre[0] + (a.cos() * b.cos() * distance) as i64,
            centre[1] + (b.sin() * distance) as i64,
            centre[2] + (a.sin() * b.cos() * distance) as i64,
        ]
    }

    /// A ship for `identity`: its model (picked once and kept), its name and
    /// registration, and its link.
    #[allow(clippy::too_many_arguments)]
    fn ship_for(
        &mut self,
        cache: &VerifiedCache,
        id: u64,
        reason: LifeReason,
        position: [i64; 3],
        anchor: [i64; 3],
        place: Option<usize>,
        dock_seconds: f64,
        here: u32,
    ) -> Option<NpcShip> {
        let roll = self.director.rng.advance();
        let identity = self.director.get_mut(id)?;
        if identity.model == 0 {
            let mut pick = npc::Random::new(roll, id as u32 ^ 0x5bd1_e995);
            identity.model = npc::model_for_type(
                identity.profession.type_index(),
                u32::from(identity.allegiance),
                &mut pick,
            );
        }
        let spec = crate::ships::npc_spec(cache, identity.model)?;
        let mut rng = npc::Random::new(roll ^ 0x1234_5678, id as u32);
        let role = identity.profession.role();
        let mut ship = match (identity.profession.civilian(), reason, place) {
            (true, LifeReason::Docked, Some(place)) => {
                npc::pad_trader(&spec, 0, anchor, place, dock_seconds, &mut rng)
            }
            (true, _, Some(place)) => {
                npc::hyperspace_arrival(&spec, 0, position, anchor, place, &mut rng)
            }
            _ => {
                let mut ship = NpcShip::new(&spec, role, position, anchor, &mut rng);
                ship.hostile = false;
                ship.state = State::Hold;
                ship
            }
        };
        ship.role = role;
        ship.type_name = spec.name.clone();
        ship.name = format!("{} {}", spec.name, identity.registration);
        ship.registration = identity.registration.clone();
        ship.life = Some(LifeLink {
            identity: id,
            reason,
        });
        if identity.profession == Profession::Pirate {
            ship.bounty = identity.bounty;
        }
        identity.spawn_reason = Some(reason);
        identity.location = Location::Active { system: here };
        Some(ship)
    }

    /// The player arrived (or loaded) in the system: its present identities
    /// become ships, up to the cap. The original's own traders count toward
    /// the density (no duplication): fewer living civilians are put in the
    /// bays when F688 already filled them.
    fn enter(&mut self, nav: &mut Navigator, cache: &VerifiedCache) {
        let here = nav.current_system_code();
        let places = Self::places(nav);
        let original_traders = nav
            .ships
            .iter()
            .filter(|ship| ship.life.is_none() && ship.role == Role::Trader && ship.alive())
            .count();
        // A load restores the living ships with the navigator: those identities
        // already have their ship.
        let linked: BTreeSet<u64> = nav
            .ships
            .iter()
            .filter_map(|ship| ship.life.map(|life| life.identity))
            .collect();
        let present: Vec<u64> = self
            .director
            .roster
            .iter()
            .filter(|identity| {
                matches!(identity.location, Location::Present { system, .. } | Location::Active { system } if system == here)
            })
            .filter(|identity| !linked.contains(&identity.id))
            .map(|identity| identity.id)
            .collect();
        for id in &linked {
            if let Some(identity) = self.director.get_mut(*id) {
                if identity.alive() && !matches!(identity.location, Location::Transit { .. }) {
                    identity.location = Location::Active { system: here };
                }
            }
        }
        let mut room = Self::room(nav);
        let mut civilians_skip = original_traders / 2;
        let mut batch = Vec::new();
        let now = nav.clock;
        for id in present {
            if room == 0 {
                break;
            }
            let Some(identity) = self.director.get(id).cloned() else {
                continue;
            };
            let until = match identity.location {
                Location::Present { until, .. } => until,
                _ => now + 3600.0,
            };
            if identity.profession.civilian() {
                if civilians_skip > 0 {
                    civilians_skip -= 1;
                    continue;
                }
                let Some(place) = Self::civilian_place(nav, &places, &identity) else {
                    continue;
                };
                let anchor = nav.bodies[place].position;
                let seconds =
                    if nav.surface_bay_reserve != 0 && nav.bodies[place].kind == Kind::Starport {
                        60.0 + (id % 120) as f64
                    } else {
                        (until - now).clamp(120.0, 8.0 * 3600.0)
                    };
                if let Some(ship) = self.ship_for(
                    cache,
                    id,
                    LifeReason::Docked,
                    anchor,
                    anchor,
                    Some(place),
                    seconds,
                    here,
                ) {
                    batch.push(ship);
                    room -= 1;
                }
            } else {
                let place = places.get((id as usize) % places.len().max(1)).copied();
                let anchor = place.map_or([0; 3], |place| nav.bodies[place].position);
                let distance = match identity.profession {
                    Profession::Pirate => 60.0 + f64::from(id as u32 % 90),
                    _ => 15.0 + f64::from(id as u32 % 30),
                } * KM;
                let position =
                    Self::around(anchor, (id as u32).wrapping_mul(0x9e37_79b9), distance);
                if let Some(ship) = self.ship_for(
                    cache,
                    id,
                    LifeReason::Patrol,
                    position,
                    anchor,
                    None,
                    0.0,
                    here,
                ) {
                    batch.push(ship);
                    room -= 1;
                }
            }
        }
        let given = nav.add_living_ships(batch);
        let _ = given;
        self.release_unplaced(nav, now);
    }

    /// An identity marked active whose ship could not be placed (no free bay)
    /// stays where it was.
    fn release_unplaced(&mut self, nav: &Navigator, now: f64) {
        let linked: BTreeSet<u64> = nav
            .ships
            .iter()
            .filter_map(|ship| ship.life.map(|life| life.identity))
            .collect();
        let here = nav.current_system_code();
        for identity in self.director.roster.iter_mut() {
            if matches!(identity.location, Location::Active { .. })
                && !linked.contains(&identity.id)
            {
                identity.location = Location::Present {
                    system: here,
                    until: now + 4.0 * 3600.0,
                    docked: identity.profession.civilian(),
                };
            }
        }
    }

    /// Hyperspace arrivals due in the player's system: they come out of an
    /// exit cloud and call traffic control (a convoy arrives together).
    fn arrivals(&mut self, nav: &mut Navigator, cache: &VerifiedCache, radio: &mut Vec<String>) {
        let here = nav.current_system_code();
        let now = nav.clock;
        let due = self.director.arrivals_due(here, now);
        if due.is_empty() {
            return;
        }
        let places = Self::places(nav);
        let mut room = Self::room(nav);
        for id in due {
            let Some(identity) = self.director.get(id).cloned() else {
                continue;
            };
            if identity.escort_of.is_some() {
                // Escorts arrive with their freighter, below.
                if !self
                    .director
                    .get(identity.escort_of.unwrap_or(0))
                    .is_some_and(|leader| matches!(leader.location, Location::Transit { to, .. } if to == here))
                {
                    let mut world = Self::world(&mut self.memo, cache);
                    self.director.arrive_unseen(id, now, &mut world);
                }
                continue;
            }
            let escorts: Vec<u64> = self
                .director
                .roster
                .iter()
                .filter(|other| {
                    other.escort_of == Some(id)
                        && matches!(other.location, Location::Transit { to, .. } if to == here)
                })
                .map(|other| other.id)
                .collect();
            if room < 1 + escorts.len() || places.is_empty() {
                let mut world = Self::world(&mut self.memo, cache);
                self.director.arrive_unseen(id, now, &mut world);
                for escort in escorts {
                    self.director.arrive_unseen(escort, now, &mut world);
                }
                continue;
            }
            let Some(place) = Self::civilian_place(nav, &places, &identity) else {
                let mut world = Self::world(&mut self.memo, cache);
                self.director.arrive_unseen(id, now, &mut world);
                for escort in escorts {
                    self.director.arrive_unseen(escort, now, &mut world);
                }
                continue;
            };
            let anchor = nav.bodies[place].position;
            let distance = (70.0 + f64::from(id as u32 % 60)) * KM;
            let position = Self::around(anchor, (id as u32).wrapping_mul(0x85eb_ca6b), distance);
            let civilian = identity.profession.civilian();
            let Some(ship) = self.ship_for(
                cache,
                id,
                LifeReason::Arrival,
                position,
                anchor,
                civilian.then_some(place),
                0.0,
                here,
            ) else {
                continue;
            };
            let mut batch = vec![ship];
            for (n, escort) in escorts.iter().enumerate() {
                let offset = npc::PIRATE_FORMATION[n.min(2)];
                let at = std::array::from_fn(|k| position[k] + offset[k]);
                if let Some(mut ship) = self.ship_for(
                    cache,
                    *escort,
                    LifeReason::Escort,
                    at,
                    anchor,
                    None,
                    0.0,
                    here,
                ) {
                    ship.leader = Some(0);
                    ship.formation = offset;
                    ship.state = State::Escort;
                    batch.push(ship);
                }
            }
            room = room.saturating_sub(batch.len());
            // F740's exit cloud marks the arrival.
            nav.effects.push(ffe_core::effects::exit_cloud(
                position,
                ffe_core::effects::PLAYER_EXIT_CLOUD_TICS,
            ));
            nav.add_living_ships(batch);
            self.director.radio.place(id, position);
            if civilian && nav.surface_bay_reserve == 0 {
                let place_name = nav.bodies[place].name.clone();
                let mut world = Self::world(&mut self.memo, cache);
                let from = world.name(identity.origin);
                if let Some(line) = self.director.radio.say(
                    id,
                    format!(
                        "{place_name} Control, this is {} inbound from {from}, requesting docking clearance.",
                        identity.callsign()
                    ),
                    false,
                    Reach::Local,
                ) {
                    radio.push(line);
                }
            }
        }
        self.release_unplaced(nav, now);
    }

    /// Ships report back: damage, deaths (with who killed them), departures,
    /// and ships that left the player's area.
    fn reconcile(&mut self, nav: &mut Navigator, cache: &VerifiedCache, radio: &mut Vec<String>) {
        let here = nav.current_system_code();
        let now = nav.clock;
        let ships: Vec<Report> = nav
            .ships
            .iter()
            .filter_map(|ship| {
                let life = ship.life?;
                Some((
                    ship.id,
                    life.identity,
                    ship.state,
                    ship.hull_fraction(),
                    ship.last_hit_by,
                    ship.jump,
                    ship.position,
                ))
            })
            .collect();
        let mut seen = BTreeSet::new();
        for (ship_id, id, state, hull, hit_by, jump, _position) in ships {
            seen.insert(id);
            let Some(identity) = self.director.get(id).cloned() else {
                // A link from another galaxy (a reseeded sidecar): the ship flies
                // on as ordinary traffic.
                if let Some(ship) = nav.ships.iter_mut().find(|ship| ship.id == ship_id) {
                    ship.life = None;
                }
                continue;
            };
            if !matches!(identity.location, Location::Active { .. }) {
                continue;
            }
            if let Some(entry) = self.director.get_mut(id) {
                entry.hull = (hull * 100.0).clamp(0.0, 100.0) as u8;
            }
            match state {
                State::Dead => self.died(nav, cache, &identity, ship_id, hit_by, radio),
                State::Flee | State::Escaped => {
                    let mut world = Self::world(&mut self.memo, cache);
                    let to = if jump.destination != 0 && jump.destination != here {
                        jump.destination
                    } else {
                        world
                            .neighbours(here, 10.0)
                            .first()
                            .map_or(here, |(code, _)| *code)
                    };
                    let travel = if jump.jump_time > 0 {
                        npc::jump_seconds(jump.jump_time)
                    } else {
                        0.6 * DAY
                    };
                    if let Some(entry) = self.director.get_mut(id) {
                        entry.origin = here;
                        entry.destination = to;
                        entry.location = Location::Transit {
                            from: here,
                            to,
                            depart: now,
                            arrive: now + travel.max(3600.0),
                        };
                    }
                    if identity.profession.civilian() && nav.surface_bay_reserve == 0 {
                        let destination = world.name(to);
                        if let Some(line) = self.director.radio.say(
                            id,
                            format!("{} departing for {destination}.", identity.callsign()),
                            false,
                            Reach::Local,
                        ) {
                            radio.push(line);
                        }
                    }
                }
                _ => {}
            }
        }
        // An active identity whose ship is gone (recycled far from the player)
        // is simply elsewhere in the system.
        for identity in self.director.roster.iter_mut() {
            if matches!(identity.location, Location::Active { system } if system == here)
                && !seen.contains(&identity.id)
            {
                identity.location = Location::Present {
                    system: here,
                    until: now + 2.0 * 3600.0,
                    docked: identity.profession.civilian(),
                };
            }
        }
    }

    /// A linked ship was destroyed: the crew may eject (rule 4), the killer
    /// gains or pays (rule 5), and a rescued victim remembers the player.
    fn died(
        &mut self,
        nav: &mut Navigator,
        cache: &VerifiedCache,
        identity: &Identity,
        ship_id: u32,
        hit_by: Option<u32>,
        radio: &mut Vec<String>,
    ) {
        let here = nav.current_system_code();
        let now = nav.clock;
        let chance = match identity.profession {
            Profession::Pirate => 50,
            Profession::Police | Profession::Military | Profession::BountyHunter => 65,
            _ => 80,
        };
        let ejected = self.director.rng.bounded(100) < chance;
        let callsign = identity.callsign();
        if let Some(entry) = self.director.get_mut(identity.id) {
            entry.wealth /= 2;
            entry.location = if ejected {
                Location::Stranded {
                    system: here,
                    until: now + 2.0 * DAY,
                }
            } else {
                Location::Dead {
                    system: here,
                    when: now,
                }
            };
        }
        let kind = if ejected {
            EventKind::Ejected
        } else {
            EventKind::Destroyed
        };
        let text = if ejected {
            format!("{callsign} was destroyed; the crew ejected.")
        } else {
            format!("{callsign} was destroyed with all hands.")
        };
        self.record(now, here, identity.id, kind, text);
        if ejected {
            if let Some(line) = self.director.radio.say(
                identity.id,
                format!("{callsign}: Ejecting! Ejecting!"),
                true,
                Reach::Near,
            ) {
                radio.push(line);
            }
        }
        match hit_by {
            Some(npc::PLAYER_ATTACKER) => {
                // The player killed a pirate who was attacking a living ship:
                // the victim remembers it (rule 5).
                let saved: Vec<u64> = self
                    .distress
                    .iter()
                    .filter(|distress| distress.attacker == ship_id)
                    .map(|distress| distress.victim)
                    .collect();
                for victim in saved {
                    let alive = nav.ships.iter().any(|ship| {
                        ship.alive() && ship.life.is_some_and(|life| life.identity == victim)
                    });
                    if let Some(entry) = self.director.get_mut(victim) {
                        entry.reputation = entry.reputation.saturating_add(40).min(100);
                        let name = entry.callsign();
                        if alive {
                            if let Some(line) = self.director.radio.say(
                                victim,
                                format!("{name}: Thank you, Commander! We owe you one."),
                                true,
                                Reach::Player,
                            ) {
                                radio.push(line);
                            }
                        }
                    }
                }
            }
            Some(killer_ship) => {
                let killer = nav
                    .ships
                    .iter()
                    .find(|ship| ship.id == killer_ship)
                    .and_then(|ship| ship.life)
                    .map(|life| life.identity);
                if let Some(killer) = killer {
                    let bounty = identity.bounty;
                    let mut claim = None;
                    if let Some(entry) = self.director.get_mut(killer) {
                        entry.kills = entry.kills.saturating_add(1);
                        match entry.profession {
                            Profession::BountyHunter
                            | Profession::Police
                            | Profession::Military
                                if bounty > 0 =>
                            {
                                entry.wealth = entry.wealth.saturating_add(bounty);
                                claim = Some(entry.callsign());
                            }
                            Profession::Pirate => {
                                entry.offences = entry.offences.saturating_add(1);
                                entry.bounty = entry.bounty.saturating_add(500);
                            }
                            _ => {}
                        }
                    }
                    if let Some(name) = claim {
                        self.record(
                            now,
                            here,
                            identity.id,
                            EventKind::BountyClaimed,
                            format!("{name} claimed {bounty} credits for {callsign}."),
                        );
                        if let Some(line) = self.director.radio.say(
                            killer,
                            format!(
                                "{name}: Target destroyed. Bounty of {bounty} credits claimed."
                            ),
                            false,
                            Reach::Near,
                        ) {
                            radio.push(line);
                        }
                    }
                }
            }
            None => {}
        }
        // An escort whose freighter died breaks off (morale after a leader's loss).
        let escorts: Vec<u64> = self
            .director
            .roster
            .iter()
            .filter(|other| other.escort_of == Some(identity.id))
            .map(|other| other.id)
            .collect();
        for escort in escorts {
            if let Some(entry) = self.director.get_mut(escort) {
                entry.escort_of = None;
                entry.morale = entry.morale.saturating_sub(30);
            }
            self.flee(
                nav,
                cache,
                escort,
                Some("Convoy lost, breaking off."),
                radio,
            );
        }
        let _ = cache;
    }

    fn record(&mut self, when: f64, system: u32, identity: u64, kind: EventKind, text: String) {
        self.director.events.push(super::Event {
            when,
            system,
            identity,
            kind,
            text,
        });
        let len = self.director.events.len();
        if len > 96 {
            self.director.events.drain(..len - 96);
        }
    }

    /// The linked ship of `id`, if it is in the system and alive.
    fn ship_of(nav: &Navigator, id: u64) -> Option<usize> {
        nav.ships
            .iter()
            .position(|ship| ship.alive() && ship.life.is_some_and(|life| life.identity == id))
    }

    /// Send `id`'s ship into hyperspace to a real neighbour (rule 4's way
    /// out), with an optional radio line.
    fn flee(
        &mut self,
        nav: &mut Navigator,
        cache: &VerifiedCache,
        id: u64,
        line: Option<&str>,
        radio: &mut Vec<String>,
    ) {
        let Some(index) = Self::ship_of(nav, id) else {
            return;
        };
        if matches!(
            nav.ships[index].state,
            State::Flee | State::Jump | State::Docked
        ) {
            return;
        }
        let here = nav.current_system_code();
        let mut world = Self::world(&mut self.memo, cache);
        let options = world.neighbours(here, 10.0);
        let pick = if options.is_empty() {
            0
        } else {
            self.director.rng.bounded(options.len().min(6) as u32) as usize
        };
        let to = options.get(pick).map_or(here, |(code, _)| *code);
        let words = HyperspaceWords {
            destination: to,
            max_range: 0,
            post_mode: nav.ships[index].ai_state(),
            // The entrance cloud stands a quarter of an hour.
            jump_time: (0.01 * npc::JUMP_TIME_PER_DAY) as u32,
        };
        let now = navigation::clock_words(nav.clock);
        let ship = &mut nav.ships[index];
        ship.npc_target = None;
        ship.hostile = false;
        ship.jump_out(words, now);
        if let (Some(text), Some(identity)) = (line, self.director.get(id)) {
            let name = identity.callsign();
            if let Some(line) =
                self.director
                    .radio
                    .say(id, format!("{name}: {text}"), true, Reach::Near)
            {
                radio.push(line);
            }
        }
    }

    /// Phase 4: piracy, reactions, police, hunters, navies, smugglers, and the
    /// player's part in it.
    fn conflict(
        &mut self,
        nav: &mut Navigator,
        cache: &VerifiedCache,
        player: PlayerView,
        radio: &mut Vec<String>,
    ) {
        let now = nav.clock;
        let real = self.director.radio.now;
        let here = nav.current_system_code();
        #[derive(Clone)]
        struct View {
            index: usize,
            ship: u32,
            id: u64,
            profession: Profession,
            allegiance: u8,
            position: [i64; 3],
            hull: f64,
            target: Option<u32>,
            state: State,
            hit_by: Option<u32>,
            bounty: u32,
            registration: String,
        }
        let views: Vec<View> = nav
            .ships
            .iter()
            .enumerate()
            .filter(|(_, ship)| ship.alive() && ship.visible())
            .filter_map(|(index, ship)| {
                let life = ship.life?;
                let identity = self.director.get(life.identity)?;
                Some(View {
                    index,
                    ship: ship.id,
                    id: life.identity,
                    profession: identity.profession,
                    allegiance: identity.allegiance,
                    position: ship.position,
                    hull: ship.hull_fraction(),
                    target: ship.npc_target,
                    state: ship.state,
                    hit_by: ship.last_hit_by,
                    bounty: identity.bounty,
                    registration: identity.registration.clone(),
                })
            })
            .collect();
        let distance = |a: [i64; 3], b: [i64; 3]| -> f64 {
            (0..3)
                .map(|k| ((a[k] - b[k]) as f64).powi(2))
                .sum::<f64>()
                .sqrt()
        };

        // a. Pirates choose prey: a living civilian nearby, or the player.
        // A fighter whose quarry has gone (docked, jumped, destroyed) stands down.
        let present: BTreeSet<u32> = nav
            .ships
            .iter()
            .filter(|ship| ship.alive() && ship.visible())
            .map(|ship| ship.id)
            .collect();
        for ship in nav.ships.iter_mut().filter(|ship| ship.life.is_some()) {
            if ship
                .npc_target
                .is_some_and(|target| !present.contains(&target))
            {
                ship.npc_target = None;
                if matches!(ship.state, State::Attack | State::Pass) && !ship.hostile {
                    ship.state = State::Hold;
                }
            }
        }
        for pirate in views.iter().filter(|v| v.profession == Profession::Pirate) {
            if pirate.state == State::Flee {
                continue;
            }
            // Rule 4: a badly hurt pirate runs, fight or no fight.
            if pirate.hull < 0.35 {
                self.flee(nav, cache, pirate.id, Some("Too hot here, I'm out!"), radio);
                continue;
            }
            if pirate.target.is_some() || matches!(pirate.state, State::Attack | State::Pass) {
                continue;
            }
            // A pirate the player has paid off before leaves the player alone.
            let paid = self
                .director
                .get(pirate.id)
                .is_some_and(|identity| identity.reputation >= 20);
            if !player.sheltered
                && !paid
                && player.cargo_tonnes > 0
                && !self.hailed.contains(&pirate.id)
                && distance(pirate.position, player.position) < 30.0 * KM
                && self.director.rng.bounded(100) < 10
            {
                self.hailed.insert(pirate.id);
                let tonnes = (player.cargo_tonnes / 4).max(1);
                self.demands.push(Demand {
                    pirate: pirate.id,
                    deadline: real + 30.0,
                    tonnes,
                });
                say(
                    &mut self.director,
                    radio,
                    pirate.id,
                    format!(
                        "Pirate {}: Commander, dump {tonnes} tonnes of cargo and you may go. You have thirty seconds.",
                        pirate.registration
                    ),
                    true,
                    Reach::Player,
                );
                continue;
            }
            let prey = views
                .iter()
                .filter(|v| v.profession.civilian() && v.id != pirate.id)
                .filter(|v| !matches!(v.state, State::Flee | State::Docked | State::Launch))
                .filter(|v| distance(v.position, pirate.position) < 100.0 * KM)
                .min_by(|a, b| {
                    distance(a.position, pirate.position)
                        .total_cmp(&distance(b.position, pirate.position))
                });
            if let Some(prey) = prey {
                if self.director.rng.bounded(100) < 15 {
                    nav.ships[pirate.index].set_ai(1, Some(Some(prey.ship)));
                    self.distress.push(Distress {
                        victim: prey.id,
                        attacker: pirate.ship,
                        when: real,
                        answered: false,
                    });
                    say(
                        &mut self.director,
                        radio,
                        pirate.id,
                        format!(
                            "Pirate {}: {}, cut your drive and drop your cargo!",
                            pirate.registration, prey.registration
                        ),
                        false,
                        Reach::Near,
                    );
                    let callsign = self
                        .director
                        .get(prey.id)
                        .map(Identity::callsign)
                        .unwrap_or_default();
                    say(
                        &mut self.director,
                        radio,
                        prey.id,
                        format!(
                            "Mayday, mayday! {callsign} under attack by pirates near {}!",
                            place_name(nav, prey.position)
                        ),
                        true,
                        Reach::System,
                    );
                }
            }
        }
        // b. The player's answer to a pirate's demand.
        let jettisoned = std::mem::take(&mut self.director.player_jettison);
        let mut keep = Vec::new();
        for mut demand in std::mem::take(&mut self.demands) {
            let Some(index) = Self::ship_of(nav, demand.pirate) else {
                continue;
            };
            if jettisoned >= demand.tonnes.min(jettisoned.max(1)) && jettisoned > 0 {
                demand.tonnes = 0;
                let registration = nav.ships[index].registration.clone();
                nav.ships[index].hostile = false;
                nav.ships[index].npc_target = None;
                if let Some(entry) = self.director.get_mut(demand.pirate) {
                    entry.reputation = entry.reputation.saturating_add(10);
                    entry.wealth = entry.wealth.saturating_add(jettisoned * 50);
                }
                say(
                    &mut self.director,
                    radio,
                    demand.pirate,
                    format!("Pirate {registration}: Pleasure doing business, Commander."),
                    true,
                    Reach::Player,
                );
                continue;
            }
            if real >= demand.deadline {
                let registration = nav.ships[index].registration.clone();
                nav.ships[index].hostile = true;
                nav.ships[index].set_ai(1, Some(None));
                if let Some(entry) = self.director.get_mut(demand.pirate) {
                    entry.reputation = entry.reputation.saturating_sub(20);
                }
                say(
                    &mut self.director,
                    radio,
                    demand.pirate,
                    format!("Pirate {registration}: Your choice, Commander."),
                    true,
                    Reach::Player,
                );
                continue;
            }
            keep.push(demand);
        }
        self.demands = keep;
        // c. Ships under fire react: dump cargo, flee, remember the player.
        for victim in views.iter().filter(|v| v.profession.civilian()) {
            let Some(attacker) = victim.hit_by else {
                continue;
            };
            if attacker == npc::PLAYER_ATTACKER && self.wronged.insert(victim.id) {
                if let Some(entry) = self.director.get_mut(victim.id) {
                    entry.reputation = entry.reputation.saturating_sub(30).max(-100);
                    entry.morale = entry.morale.saturating_sub(25);
                }
                say(
                    &mut self.director,
                    radio,
                    victim.id,
                    format!(
                        "{}: Commander, why are you firing on us?!",
                        victim.registration
                    ),
                    true,
                    Reach::Player,
                );
            }
            let morale = self
                .director
                .get(victim.id)
                .map_or(50, |identity| identity.morale);
            let has_cargo = self
                .director
                .get(victim.id)
                .is_some_and(|identity| identity.cargo.is_some());
            if victim.hull < 0.8 && has_cargo && (morale < 70 || victim.hull < 0.6) {
                self.dump_cargo(nav, victim.index, victim.id);
                if let Some(robber) = nav.ships.iter().find(|ship| ship.id == attacker) {
                    let robber_id = robber.life.map(|life| life.identity);
                    if let Some(robber) = nav.ships.iter_mut().find(|ship| ship.id == attacker) {
                        if robber.npc_target == Some(victim.ship) && robber.life.is_some() {
                            robber.npc_target = None;
                            robber.state = State::Hold;
                        }
                    }
                    if let Some(robber_id) = robber_id {
                        if let Some(entry) = self.director.get_mut(robber_id) {
                            entry.offences = entry.offences.saturating_add(1);
                            entry.bounty = entry.bounty.saturating_add(250);
                        }
                    }
                }
                self.record(
                    now,
                    here,
                    victim.id,
                    EventKind::Robbed,
                    format!("{} dumped its cargo under fire.", victim.registration),
                );
                say(
                    &mut self.director,
                    radio,
                    victim.id,
                    format!("{}: Dumping cargo! Hold your fire!", victim.registration),
                    true,
                    Reach::Near,
                );
            } else if victim.hull < 0.25 && morale < 30 && self.director.rng.bounded(100) < 30 {
                // Rule 4: the crew abandon a crippled ship; the hulk drifts as
                // salvage and the crew are picked up later (rule 5).
                self.abandon(nav, victim.index, victim.id, radio);
            } else if victim.hull < 0.5 || morale < 15 {
                self.flee(
                    nav,
                    cache,
                    victim.id,
                    Some("Jumping out! Jumping out!"),
                    radio,
                );
            }
        }
        // Civilians who fear the player keep away; friends say hello.
        for civilian in views.iter().filter(|v| v.profession.civilian()) {
            let reputation = self
                .director
                .get(civilian.id)
                .map_or(0, |identity| identity.reputation);
            let near =
                distance(civilian.position, player.position) < 15.0 * KM && !player.sheltered;
            if !near || self.hailed.contains(&civilian.id) {
                continue;
            }
            if reputation <= -50 {
                self.hailed.insert(civilian.id);
                self.flee(
                    nav,
                    cache,
                    civilian.id,
                    Some("It's that maniac again! Jumping out!"),
                    radio,
                );
            } else if reputation >= 30 {
                self.hailed.insert(civilian.id);
                say(
                    &mut self.director,
                    radio,
                    civilian.id,
                    format!(
                        "{}: Good to see you again, Commander. Safe travels.",
                        civilian.registration
                    ),
                    false,
                    Reach::Player,
                );
            }
        }
        // d. Police answer distress calls, and call for help when outnumbered.
        let police: Vec<&View> = views
            .iter()
            .filter(|v| matches!(v.profession, Profession::Police))
            .collect();
        for distress in self
            .distress
            .iter_mut()
            .filter(|d| !d.answered && real - d.when < 120.0)
        {
            let attacker_alive = nav
                .ships
                .iter()
                .any(|ship| ship.id == distress.attacker && ship.alive());
            if !attacker_alive {
                distress.answered = true;
                continue;
            }
            let attacker_reg = nav
                .ships
                .iter()
                .find(|ship| ship.id == distress.attacker)
                .map(|ship| ship.registration.clone())
                .unwrap_or_default();
            if let Some(officer) = police.iter().find(|p| p.target.is_none()) {
                nav.ships[officer.index].set_ai(1, Some(Some(distress.attacker)));
                distress.answered = true;
                if let Some(line) = self.director.radio.say(
                    officer.id,
                    format!(
                        "This is police {}. {attacker_reg}, break off or be destroyed.",
                        officer.registration
                    ),
                    true,
                    Reach::Near,
                ) {
                    radio.push(line);
                }
            }
        }
        let fighting_pirates = views
            .iter()
            .filter(|v| {
                v.profession == Profession::Pirate
                    && (v.target.is_some() || matches!(v.state, State::Attack | State::Pass))
            })
            .count();
        let unanswered = self
            .distress
            .iter()
            .any(|d| !d.answered && real - d.when < 120.0);
        if (unanswered || fighting_pirates > police.len())
            && police.len() < 4
            && Self::room(nav) > 0
        {
            // A patrol from the system (an identity, never invented) launches.
            let reserve = self
                .director
                .roster
                .iter()
                .find(|identity| {
                    identity.profession == Profession::Police
                        && matches!(identity.location, Location::Present { system, .. } if system == here)
                })
                .map(|identity| identity.id);
            if let Some(reserve) = reserve {
                let places = Self::places(nav);
                if let Some(&place) = places.first() {
                    let anchor = nav.bodies[place].position;
                    let position = Self::around(anchor, reserve as u32, 8.0 * KM);
                    if let Some(mut ship) = self.ship_for(
                        cache,
                        reserve,
                        LifeReason::Response,
                        position,
                        anchor,
                        None,
                        0.0,
                        here,
                    ) {
                        ship.responding = true;
                        nav.add_living_ships(vec![ship]);
                        self.director.radio.place(reserve, position);
                        let callsign = self
                            .director
                            .get(reserve)
                            .map(Identity::callsign)
                            .unwrap_or_default();
                        let text = if police.is_empty() {
                            format!(
                                "{} Control: patrol {callsign} launching.",
                                nav.bodies[place].name
                            )
                        } else {
                            format!("{callsign}: Backup on the way.")
                        };
                        if let Some(line) =
                            self.director.radio.say(reserve, text, true, Reach::Local)
                        {
                            radio.push(line);
                        }
                    }
                }
            }
        }
        // e. Bounty hunters go after wanted ships.
        for hunter in views
            .iter()
            .filter(|v| v.profession == Profession::BountyHunter && v.target.is_none())
        {
            if self
                .director
                .get(hunter.id)
                .is_some_and(|identity| identity.escort_of.is_some())
            {
                continue;
            }
            let quarry = views
                .iter()
                .filter(|v| v.id != hunter.id && v.bounty > 0)
                .filter(|v| distance(v.position, hunter.position) < 200.0 * KM)
                .min_by(|a, b| {
                    distance(a.position, hunter.position)
                        .total_cmp(&distance(b.position, hunter.position))
                });
            if let Some(quarry) = quarry {
                if self.director.rng.bounded(100) < 20 {
                    nav.ships[hunter.index].set_ai(1, Some(Some(quarry.ship)));
                    if let Some(line) = self.director.radio.say(
                        hunter.id,
                        format!(
                            "Hunter {}: {}, there are {} credits on your head.",
                            hunter.registration, quarry.registration, quarry.bounty
                        ),
                        false,
                        Reach::Near,
                    ) {
                        radio.push(line);
                    }
                }
            }
        }
        // f. Navies of rival powers warn, then fight.
        for a in views
            .iter()
            .filter(|v| v.profession == Profession::Military && v.target.is_none())
        {
            for b in views.iter().filter(|v| {
                v.profession == Profession::Military
                    && v.allegiance != a.allegiance
                    && v.allegiance != 0
                    && a.allegiance != 0
            }) {
                if distance(a.position, b.position) > 150.0 * KM {
                    continue;
                }
                let key = (a.id.min(b.id), a.id.max(b.id));
                match self.warned.get(&key).copied() {
                    None => {
                        self.warned.insert(key, real);
                        let power = if a.allegiance == 1 {
                            "Imperial"
                        } else {
                            "Federal"
                        };
                        if let Some(line) = self.director.radio.say(
                            a.id,
                            format!(
                                "This is the {power} Navy. {}, leave this space or we open fire.",
                                b.registration
                            ),
                            false,
                            Reach::Local,
                        ) {
                            radio.push(line);
                        }
                    }
                    Some(when) if real - when > 20.0 => {
                        nav.ships[a.index].set_ai(1, Some(Some(b.ship)));
                    }
                    _ => {}
                }
            }
        }
        // g. Smugglers run from patrols.
        for smuggler in views
            .iter()
            .filter(|v| v.profession == Profession::Smuggler)
        {
            if views.iter().any(|p| {
                matches!(p.profession, Profession::Police | Profession::Military)
                    && distance(p.position, smuggler.position) < 40.0 * KM
            }) {
                self.flee(nav, cache, smuggler.id, None, radio);
            }
        }
        // h. Police inspect a player carrying illegal goods.
        if !player.sheltered && player.illegal_tonnes > 0 {
            for officer in &police {
                if self.inspections.iter().any(|i| i.police == officer.id)
                    || self.hailed.contains(&officer.id)
                    || distance(officer.position, player.position) > 15.0 * KM
                {
                    continue;
                }
                self.hailed.insert(officer.id);
                self.inspections.push(Inspection {
                    police: officer.id,
                    deadline: real + 30.0,
                });
                if let Some(line) = self.director.radio.say(
                    officer.id,
                    format!(
                        "Police {}: Commander, reduce thrust and prepare for a cargo inspection.",
                        officer.registration
                    ),
                    true,
                    Reach::Player,
                ) {
                    radio.push(line);
                }
            }
        }
        let mut keep = Vec::new();
        for inspection in std::mem::take(&mut self.inspections) {
            if real < inspection.deadline {
                keep.push(inspection);
                continue;
            }
            let Some(index) = Self::ship_of(nav, inspection.police) else {
                continue;
            };
            let registration = nav.ships[index].registration.clone();
            let close = distance(nav.ships[index].position, player.position) < 20.0 * KM;
            if close && player.speed < 100.0 && !player.sheltered {
                // A fine in tenths of a credit, against this jurisdiction.
                let fine = player.illegal_tonnes.saturating_mul(500);
                let slot = nav.jurisdiction.min(5);
                nav.legal.fines[slot] = nav.legal.fines[slot].saturating_add(fine);
                if let Some(line) = self.director.radio.say(
                    inspection.police,
                    format!(
                        "Police {registration}: Illegal cargo found. A fine of ${}.{} has been issued.",
                        fine / 10,
                        fine % 10
                    ),
                    true,
                    Reach::Player,
                ) {
                    radio.push(line);
                }
            } else if !player.sheltered {
                nav.ships[index].hostile = true;
                nav.ships[index].set_ai(1, Some(None));
                if let Some(line) = self.director.radio.say(
                    inspection.police,
                    format!("Police {registration}: You were ordered to stop. Open fire!"),
                    true,
                    Reach::Player,
                ) {
                    radio.push(line);
                }
            }
        }
        self.inspections = keep;
        self.distress.retain(|d| real - d.when < 300.0);
    }

    /// The crew abandon ship: the identity is stranded (rescued in two days
    /// with a new ship), the hulk stays as an F1098-style derelict, drifting
    /// on its velocity, and the ship leaves the traffic list without an
    /// explosion.
    fn abandon(&mut self, nav: &mut Navigator, index: usize, id: u64, radio: &mut Vec<String>) {
        let here = nav.current_system_code();
        let now = nav.clock;
        let ship = &mut nav.ships[index];
        let derelict =
            ffe_core::effects::derelict(ship.model, ship.position, ship.velocity, ship.axes());
        ship.state = State::Dead;
        ship.death = 0.0;
        ship.npc_target = None;
        nav.effects.push(derelict);
        let Some(identity) = self.director.get_mut(id) else {
            return;
        };
        identity.location = Location::Stranded {
            system: here,
            until: now + 2.0 * DAY,
        };
        identity.wealth /= 2;
        identity.model = 0;
        let callsign = identity.callsign();
        self.record(
            now,
            here,
            id,
            EventKind::Ejected,
            format!("{callsign} was abandoned; the hulk drifts as salvage."),
        );
        say(
            &mut self.director,
            radio,
            id,
            format!("{callsign}: Abandon ship! All hands to the capsules!"),
            true,
            Reach::Near,
        );
    }

    /// Drop the cargo as canisters (anyone may scoop them, the player too).
    fn dump_cargo(&mut self, nav: &mut Navigator, index: usize, id: u64) {
        let Some(cargo) = self
            .director
            .get_mut(id)
            .and_then(|identity| identity.cargo.take())
        else {
            return;
        };
        let ship = &nav.ships[index];
        let axes = ship.axes();
        let (position, velocity) = (ship.position, ship.velocity);
        let pods = u32::from(cargo.tonnes).clamp(1, 4);
        let mut rng = npc::Random::new(self.director.rng.advance(), id as u32);
        for pod in 0..pods {
            let push = [
                axes[2][0] * -2000.0 + f64::from(pod) * 300.0,
                axes[2][1] * -2000.0,
                axes[2][2] * -2000.0 - f64::from(pod) * 300.0,
            ];
            nav.effects.push(ffe_core::effects::canister(
                position,
                velocity,
                axes,
                push,
                u16::from(cargo.good),
                &mut rng,
            ));
        }
    }

    /// F377's "Surrender or die" to a living ship: a frightened civilian cuts
    /// its drive and dumps its cargo; a brave one or anyone else refuses.
    /// `None` for a ship with no identity (the original's reply stands).
    pub fn surrender(&mut self, nav: &mut Navigator, ship_id: u32) -> Option<String> {
        let index = nav.ships.iter().position(|ship| ship.id == ship_id)?;
        let id = nav.ships[index].life?.identity;
        let identity = self.director.get(id)?.clone();
        let hull = nav.ships[index].hull_fraction();
        if identity.profession.civilian() && (identity.morale < 60 || hull < 0.7) {
            self.dump_cargo(nav, index, id);
            let ship = &mut nav.ships[index];
            ship.state = State::Hold;
            ship.speed = 0.0;
            ship.velocity = [0.0; 3];
            ship.npc_target = None;
            if let Some(entry) = self.director.get_mut(id) {
                entry.reputation = entry.reputation.saturating_sub(20).max(-100);
                entry.morale = entry.morale.saturating_sub(20);
            }
            Some(format!(
                "{}: Don't shoot! We surrender. Dumping cargo.",
                identity.callsign()
            ))
        } else {
            Some(format!("{}: Not a chance.", identity.callsign()))
        }
    }

    /// The commander of a living ship, for the targeting computer's readout.
    /// `None` for the original's traffic.
    pub fn commander(&self, ship: &NpcShip) -> Option<String> {
        let life = ship.life?;
        self.director
            .get(life.identity)
            .map(|identity| identity.commander.clone())
    }

    /// The debug inspector's lines for the ship `ship_id`.
    pub fn inspect(&mut self, nav: &Navigator, cache: &VerifiedCache, ship_id: u32) -> Vec<String> {
        let Some(ship) = nav.ships.iter().find(|ship| ship.id == ship_id) else {
            return vec!["No such ship.".to_owned()];
        };
        let Some(life) = ship.life else {
            return vec![format!(
                "{}: the original's traffic (no identity).",
                ship.name
            )];
        };
        let mut lines = vec![format!("{} AI state {:?}", ship.name, ship.state)];
        let mut world = Self::world(&mut self.memo, cache);
        lines.extend(self.director.describe(life.identity, &mut world));
        lines
    }

    /// The roster summary `--living-dump` prints.
    pub fn dump(&mut self, cache: &VerifiedCache) -> String {
        let mut world = Self::world(&mut self.memo, cache);
        let mut out = format!(
            "living galaxy: {} identities, clock {:.0}\n",
            self.director.roster.len(),
            self.director.clock
        );
        for identity in self.director.roster.iter().take(200) {
            let place = match identity.location {
                Location::Present { system, docked, .. } => {
                    format!(
                        "{} {}",
                        if docked { "docked at" } else { "in" },
                        world.name(system)
                    )
                }
                Location::Transit { from, to, .. } => {
                    format!("{} -> {}", world.name(from), world.name(to))
                }
                Location::Active { system } => format!("flying in {}", world.name(system)),
                Location::Stranded { system, .. } => format!("stranded at {}", world.name(system)),
                Location::Dead { system, .. } => format!("dead at {}", world.name(system)),
            };
            out.push_str(&format!(
                "#{} {} {} ({}) {place}\n",
                identity.id,
                identity.profession.label(),
                identity.commander,
                identity.registration
            ));
        }
        for event in self.director.events.iter().rev().take(20) {
            out.push_str(&format!("  [{:.0}] {}\n", event.when, event.text));
        }
        out
    }
}

/// The nearest place or planet's name to `position`.
fn place_name(nav: &Navigator, position: [i64; 3]) -> String {
    let distance = |a: [i64; 3], b: [i64; 3]| -> f64 {
        (0..3)
            .map(|k| ((a[k] - b[k]) as f64).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    nav.bodies
        .iter()
        .filter(|body| body.kind.is_place() || matches!(body.kind, Kind::Planet))
        .min_by(|a, b| distance(a.position, position).total_cmp(&distance(b.position, position)))
        .map_or_else(|| "here".to_owned(), |body| body.name.clone())
}

/// A radio line through the range check and the rate limits.
fn say(
    director: &mut Director,
    radio: &mut Vec<String>,
    id: u64,
    text: String,
    urgent: bool,
    reach: Reach,
) {
    if let Some(line) = director.radio.say(id, text, urgent, reach) {
        radio.push(line);
    }
}

/// Cargo the player's hold would carry (for the inspector's tests).
#[allow(dead_code)]
fn cargo_value(cargo: &Cargo) -> u32 {
    u32::from(cargo.tonnes) * 60
}
