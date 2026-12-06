//! `enhancement-21`: the living galaxy (off by default).
//!
//! Ships become people. Every NPC the director makes is an [`Identity`] (a
//! commander, a registration, a profession, wealth, a criminal record, a
//! reputation with the player and a [`Location`]) that lives in a galaxy-wide
//! roster whether or not the player is anywhere near. Identities travel
//! between real systems on game-clock timestamps, so time acceleration and the
//! gap between a save and a load only advance the clock: a trader that jumped
//! to Lave is found at Lave later. Systems away from the player run as a coarse
//! event queue (departures, arrivals, trading, statistical piracy and police
//! work); the player's own system gets real ships (`bridge`), each linked to its
//! identity by `NpcShip::life`.
//!
//! The director has its own random stream, saved with it in the sidecar
//! (`sidecar`), so with the enhancement off the shared pair and the original's
//! traffic are untouched, and with it on the original's F688 traffic still
//! spawns as it always did (the director only fills the difference).
//!
//! The six rules the design is held to (the owner's):
//! 1. NPCs never appear to exist only for the player.
//! 2. Every civilian ship has a purpose and a destination.
//! 3. Every message reflects an actual event or NPC intention.
//! 4. NPCs value survival over fighting to the death.
//! 5. Events leave consequences in the universe.
//! 6. Anything the player can reasonably do, an NPC can potentially do.

pub mod bridge;
pub mod sidecar;

use ffe_core::npc::Random;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Seconds in a game day.
pub const DAY: f64 = 86_400.0;
/// The sidecar format.
pub const VERSION: u32 = 1;
/// The most identities the roster keeps (dead ones are pruned first).
pub const MAX_ROSTER: usize = 900;
/// The most off-screen events [`Director::advance`] runs per call: a long
/// time-acceleration step catches up over several frames.
pub const EVENT_BUDGET: usize = 400;
/// How many recent events the director keeps for the inspector and the news.
const MAX_EVENTS: usize = 96;
/// How far around the player the director keeps systems populated (light years).
pub const POPULATED_REACH: f64 = 16.0;

/// The player's choices for the living galaxy (`config.cfg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub persistent: bool,
    pub conflict: bool,
    pub radio: bool,
    /// 0 quiet, 1 normal, 2 busy.
    pub density: u8,
    /// The cap on active ships (all traffic) in the player's system.
    pub max_ships: u8,
}

impl Settings {
    /// `e` is the switches that act now (`catalog::active`); the traffic numbers
    /// come from `config`.
    pub fn from_config(config: &crate::settings::Config, e: crate::settings::Enhancements) -> Self {
        Self {
            enabled: e.living_galaxy,
            persistent: e.living_persistent,
            conflict: e.living_conflict,
            radio: e.living_radio,
            density: config.living_density.min(2),
            max_ships: config.living_max_ships.clamp(4, 100),
        }
    }

    /// The density multiplier: quiet, normal, busy.
    pub fn density_factor(self) -> f64 {
        [0.5, 1.0, 1.75][usize::from(self.density.min(2))]
    }
}

/// What an identity does for a living.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Profession {
    Trader,
    /// A heavy bulk carrier, flying convoys with escorts in industrial systems.
    Freighter,
    /// A passenger liner on long routes.
    Liner,
    /// A prospector working the system's asteroids and planets.
    Miner,
    /// A trader carrying illegal goods; avoids patrols.
    Smuggler,
    Pirate,
    /// An independent hunter of wanted ships (and a convoy's hired escort).
    BountyHunter,
    /// A system patrol; stays at home.
    Police,
    /// A navy ship of the system's allegiance.
    Military,
}

impl Profession {
    pub const ALL: [Profession; 9] = [
        Profession::Trader,
        Profession::Freighter,
        Profession::Liner,
        Profession::Miner,
        Profession::Smuggler,
        Profession::Pirate,
        Profession::BountyHunter,
        Profession::Police,
        Profession::Military,
    ];

    /// A civilian: it docks, trades and always has a destination (rule 2).
    pub fn civilian(self) -> bool {
        matches!(
            self,
            Profession::Trader
                | Profession::Freighter
                | Profession::Liner
                | Profession::Miner
                | Profession::Smuggler
        )
    }

    /// The word the radio and the inspector use.
    pub fn label(self) -> &'static str {
        match self {
            Profession::Trader => "trader",
            Profession::Freighter => "freighter",
            Profession::Liner => "liner",
            Profession::Miner => "miner",
            Profession::Smuggler => "trader",
            Profession::Pirate => "pirate",
            Profession::BountyHunter => "bounty hunter",
            Profession::Police => "police",
            Profession::Military => "navy",
        }
    }

    /// The flight role a spawned ship takes.
    pub fn role(self) -> ffe_core::npc::Role {
        use ffe_core::npc::Role;
        match self {
            Profession::Freighter | Profession::Liner => Role::Shuttle,
            Profession::Pirate | Profession::BountyHunter => Role::Pirate,
            Profession::Police => Role::Police,
            Profession::Military => Role::Military,
            _ => Role::Trader,
        }
    }

    /// F635's type table the ship's model comes from (F772's index).
    pub fn type_index(self) -> usize {
        match self {
            Profession::Trader | Profession::Miner | Profession::Smuggler => 0x1,
            Profession::Freighter | Profession::Liner => 0xf,
            Profession::Pirate => 0xa,
            Profession::BountyHunter => 0xb,
            Profession::Police => 0xe,
            Profession::Military => 0x2,
        }
    }

    /// How long a stay lasts, in hours (low, high).
    fn dwell_hours(self) -> (u32, u32) {
        match self {
            Profession::Police => (24, 96),
            Profession::Military => (12, 72),
            Profession::Pirate => (8, 60),
            Profession::BountyHunter => (6, 36),
            Profession::Liner => (4, 16),
            Profession::Freighter => (12, 48),
            _ => (6, 40),
        }
    }

    /// The farthest jump the profession makes (light years).
    fn range(self) -> f64 {
        match self {
            Profession::Police => 0.0,
            Profession::Liner | Profession::BountyHunter => 12.0,
            Profession::Smuggler | Profession::Military => 10.0,
            Profession::Freighter | Profession::Miner => 6.0,
            _ => 8.0,
        }
    }

    /// Starting wealth (credits).
    fn wealth(self) -> u32 {
        match self {
            Profession::Liner | Profession::Freighter => 60_000,
            Profession::Military | Profession::Police => 20_000,
            Profession::Pirate | Profession::BountyHunter => 15_000,
            _ => 8_000,
        }
    }
}

/// Where an identity is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Location {
    /// In a system until `until`: docked at one of its places (civilians) or
    /// about its business there (patrols, pirates, hunters).
    Present {
        system: u32,
        until: f64,
        docked: bool,
    },
    /// In hyperspace from `from` to `to`, arriving at `arrive`.
    Transit {
        from: u32,
        to: u32,
        depart: f64,
        arrive: f64,
    },
    /// A ship in the player's system right now (`NpcShip::life` points here).
    Active { system: u32 },
    /// Lost its ship (ejected); picked up and back at a station at `until`.
    Stranded { system: u32, until: f64 },
    /// Killed at `when`. Kept a while so the inspector and the news can name it.
    Dead { system: u32, when: f64 },
}

impl Location {
    /// The system it is in (not in transit, not dead).
    pub fn system(&self) -> Option<u32> {
        match *self {
            Location::Present { system, .. }
            | Location::Active { system }
            | Location::Stranded { system, .. } => Some(system),
            _ => None,
        }
    }
}

/// A cargo manifest line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cargo {
    /// The market commodity index.
    pub good: u8,
    pub tonnes: u16,
    pub illegal: bool,
}

/// One persistent NPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    /// Stable for the life of the roster; never a ship id or object slot.
    pub id: u64,
    pub commander: String,
    pub registration: String,
    pub profession: Profession,
    /// The ship model; 0 until it is first given a ship (and after it loses one).
    pub model: u32,
    /// The allegiance it serves or registers with (1 Imperial, 2 Federal, 0 none).
    pub allegiance: u8,
    pub wealth: u32,
    /// Crimes on record and the bounty they carry (credits).
    pub offences: u16,
    pub bounty: u32,
    /// What it thinks of the player: -100 enemy .. 100 friend.
    pub reputation: i8,
    pub location: Location,
    /// Where its current journey started and where it is going (rule 2).
    pub origin: u32,
    pub destination: u32,
    pub cargo: Option<Cargo>,
    /// 0..100: low morale flees, dumps cargo and ejects (rule 4).
    pub morale: u8,
    /// Hull left, 0..100.
    pub hull: u8,
    /// Fuel left, 0..100; a low tank detours to a star to scoop.
    pub fuel: u8,
    pub kills: u16,
    /// The convoy freighter this identity escorts, if any.
    pub escort_of: Option<u64>,
    /// Why it was last put in the player's system (the inspector shows it).
    #[serde(default)]
    pub spawn_reason: Option<ffe_core::npc::LifeReason>,
}

impl Identity {
    /// When the director must next act for it, if ever.
    pub fn next_event(&self) -> Option<f64> {
        match self.location {
            Location::Present { until, .. } | Location::Stranded { until, .. } => Some(until),
            Location::Transit { arrive, .. } => Some(arrive),
            Location::Active { .. } | Location::Dead { .. } => None,
        }
    }

    pub fn alive(&self) -> bool {
        !matches!(self.location, Location::Dead { .. })
    }

    /// The one-line description the radio and the inspector use.
    pub fn callsign(&self) -> String {
        if self.registration.is_empty() {
            format!("{} {}", self.profession.label(), self.commander)
        } else {
            format!("{} {}", self.profession.label(), self.registration)
        }
    }
}

/// What the director needs to know about a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemInfo {
    pub inhabited: bool,
    /// The market's population class (0..).
    pub population: u32,
    /// The market's danger class (0..).
    pub danger: u32,
    /// 1 Imperial, 2 Federal, otherwise independent.
    pub allegiance: u8,
}

/// The galaxy as the director sees it (the cache in the game, a table in tests).
pub trait World {
    fn info(&mut self, code: u32) -> SystemInfo;
    /// Inhabited systems within `reach` light years of `code`, with distances.
    fn neighbours(&mut self, code: u32, reach: f64) -> Vec<(u32, f64)>;
    /// A person's name for `seed`.
    fn person(&mut self, seed: u32) -> String;
    /// A ship registration for `seed`.
    fn registration(&mut self, seed: u32) -> String;
    /// A system's name.
    fn name(&mut self, code: u32) -> String;
}

/// Something that happened (rule 5: it changes the roster, not just the text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub when: f64,
    pub system: u32,
    pub identity: u64,
    pub kind: EventKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    Departed,
    Arrived,
    Scooped,
    Robbed,
    Ejected,
    Destroyed,
    Rescued,
    Arrested,
    BountyClaimed,
}

/// How far a radio line carries, measured from the speaking ship to the
/// player. Ship-to-ship talk is only heard close by; traffic control talk
/// around the port the player is near; a distress call across the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Ship-to-ship talk (threats, warnings, bounty claims, ejections):
    /// [`RADIO_NEAR`].
    Near,
    /// Traffic control (docking requests, departures, a patrol launching):
    /// [`RADIO_LOCAL`].
    Local,
    /// A broadcast every ship in the system hears (a mayday).
    System,
    /// Said to the player, who is always in range when it is said (a pirate's
    /// demand, an inspection, thanks).
    Player,
}

/// Millimetres: ship-to-ship range (the targeting computer's 50 km).
pub const RADIO_NEAR: f64 = 50.0e6;
/// Millimetres: traffic control range around the speaker (500 km).
pub const RADIO_LOCAL: f64 = 500.0e6;

/// The radio's rate limits (rule 3 keeps every line real; this keeps them few).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Radio {
    /// Real seconds since the session began (the caller advances it).
    pub now: f64,
    last_any: f64,
    last_by: BTreeMap<u64, f64>,
    recent: Vec<(f64, String)>,
    /// The player's position this tick (`None`: everything is heard).
    #[serde(skip)]
    listener: Option<[i64; 3]>,
    /// Each speaking identity's ship position this tick.
    #[serde(skip)]
    speakers: BTreeMap<u64, [i64; 3]>,
}

/// Real seconds between two radio lines from one identity, between any two
/// lines, and before the same line may repeat.
pub const RADIO_PER_SHIP: f64 = 40.0;
pub const RADIO_GAP: f64 = 5.0;
pub const RADIO_REPEAT: f64 = 120.0;

impl Radio {
    /// Where the player is this tick; forgets last tick's speakers.
    pub fn listen(&mut self, at: [i64; 3]) {
        self.listener = Some(at);
        self.speakers.clear();
    }

    /// Where `identity`'s ship is this tick.
    pub fn place(&mut self, identity: u64, at: [i64; 3]) {
        self.speakers.insert(identity, at);
    }

    /// Whether the player can hear `identity` at `reach`. A Near or Local line
    /// from a ship with no known position is not heard.
    pub fn heard(&self, identity: u64, reach: Reach) -> bool {
        let range = match reach {
            Reach::System | Reach::Player => return true,
            Reach::Near => RADIO_NEAR,
            Reach::Local => RADIO_LOCAL,
        };
        let Some(listener) = self.listener else {
            return true;
        };
        self.speakers.get(&identity).is_some_and(|speaker| {
            (0..3)
                .map(|k| ((speaker[k] - listener[k]) as f64).powi(2))
                .sum::<f64>()
                .sqrt()
                <= range
        })
    }

    /// `text` from `identity`, if the player is in range at `reach` and the
    /// limits allow it now. A line out of range is not heard and spends none
    /// of the limits. An urgent line (a mayday) skips the global gap but not
    /// the repeat rule.
    pub fn say(
        &mut self,
        identity: u64,
        text: String,
        urgent: bool,
        reach: Reach,
    ) -> Option<String> {
        if !self.heard(identity, reach) {
            return None;
        }
        let now = self.now;
        if !urgent && now - self.last_any < RADIO_GAP && self.last_any > 0.0 {
            return None;
        }
        if self
            .last_by
            .get(&identity)
            .is_some_and(|last| now - last < RADIO_PER_SHIP)
            && !urgent
        {
            return None;
        }
        self.recent.retain(|(when, _)| now - when < RADIO_REPEAT);
        if self.recent.iter().any(|(_, line)| *line == text) {
            return None;
        }
        self.recent.push((now, text.clone()));
        self.last_any = now;
        self.last_by.insert(identity, now);
        Some(text)
    }
}

/// The galaxy-wide roster and its scheduler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Director {
    pub version: u32,
    /// The game clock the off-screen simulation has reached.
    pub clock: f64,
    /// The director's own stream (never the shared pair).
    pub rng: Random,
    pub next_id: u64,
    pub roster: Vec<Identity>,
    /// When each system was last populated.
    populated: BTreeMap<u32, f64>,
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub radio: Radio,
    /// Tonnes the player jettisoned since the bridge last looked (a pirate's
    /// demand is met by it).
    #[serde(skip)]
    pub player_jettison: u32,
}

impl Director {
    /// A fresh galaxy. `seed` comes from the save (the start system and clock),
    /// so the same start gives the same galaxy.
    pub fn new(seed: u32, clock: f64) -> Self {
        Self {
            version: VERSION,
            clock,
            rng: Random::new(seed ^ 0x4c49_5645, seed.rotate_left(11) ^ 0x4741_4c58),
            next_id: 1,
            roster: Vec::new(),
            populated: BTreeMap::new(),
            events: Vec::new(),
            radio: Radio::default(),
            player_jettison: 0,
        }
    }

    fn roll(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            self.rng.bounded(bound)
        }
    }

    fn hours(&mut self, (low, high): (u32, u32)) -> f64 {
        f64::from(low + self.roll(high.saturating_sub(low) + 1)) * 3600.0
    }

    pub fn get(&self, id: u64) -> Option<&Identity> {
        self.roster.iter().find(|identity| identity.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Identity> {
        self.roster.iter_mut().find(|identity| identity.id == id)
    }

    fn record(&mut self, when: f64, system: u32, identity: u64, kind: EventKind, text: String) {
        self.events.push(Event {
            when,
            system,
            identity,
            kind,
            text,
        });
        if self.events.len() > MAX_EVENTS {
            let extra = self.events.len() - MAX_EVENTS;
            self.events.drain(..extra);
        }
    }

    /// A new identity of `profession` with its home in `system`.
    pub fn create(
        &mut self,
        profession: Profession,
        system: u32,
        location: Location,
        world: &mut dyn World,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let seed = self.rng.advance();
        let info = world.info(system);
        let smuggling = profession == Profession::Smuggler;
        let good = self.roll(32) as u8;
        let cargo = profession.civilian().then(|| Cargo {
            good,
            tonnes: 5 + self.roll(60) as u16,
            illegal: smuggling,
        });
        let allegiance = match profession {
            Profession::Police | Profession::Military => info.allegiance,
            _ => [1, 2, 0][self.roll(3) as usize],
        };
        let identity = Identity {
            id,
            commander: world.person(seed),
            registration: world.registration(seed.rotate_left(7)),
            profession,
            model: 0,
            allegiance,
            wealth: profession.wealth() / 2 + self.roll(profession.wealth()),
            offences: if profession == Profession::Pirate {
                1 + self.roll(6) as u16
            } else {
                0
            },
            bounty: if profession == Profession::Pirate {
                200 + self.roll(2_800)
            } else {
                0
            },
            reputation: 0,
            location,
            origin: system,
            destination: system,
            cargo,
            morale: 40 + self.roll(50) as u8,
            hull: 100,
            fuel: 40 + self.roll(60) as u8,
            kills: 0,
            escort_of: None,
            spawn_reason: None,
        };
        self.roster.push(identity);
        id
    }

    /// The identities that belong to `system` now or within the next day.
    fn presence(&self, system: u32, now: f64, profession: Profession) -> usize {
        self.roster
            .iter()
            .filter(|identity| identity.profession == profession && identity.alive())
            .filter(|identity| match identity.location {
                Location::Present { system: s, .. } | Location::Active { system: s } => s == system,
                Location::Transit { to, arrive, .. } => to == system && arrive - now < DAY,
                _ => false,
            })
            .count()
    }

    /// How many of each profession `system` should hold.
    fn targets(
        &mut self,
        system: u32,
        density: f64,
        world: &mut dyn World,
    ) -> Vec<(Profession, usize)> {
        let info = world.info(system);
        if !info.inhabited {
            // Only pirates and hunters loiter in empty systems.
            let pirates = ((f64::from(info.danger.min(8)) * 0.5) * density).round() as usize;
            return vec![(Profession::Pirate, pirates.min(3))];
        }
        let scale = |base: f64| ((base * density).round() as usize).min(24);
        let population = f64::from(info.population.min(12));
        let danger = f64::from(info.danger.min(8));
        let contested = info.allegiance != 0
            && world
                .neighbours(system, 10.0)
                .iter()
                .take(12)
                .any(|(code, _)| {
                    let other = world.info(*code).allegiance;
                    other != 0 && other != info.allegiance
                });
        vec![
            (Profession::Trader, scale(2.0 + population * 0.6)),
            (
                Profession::Freighter,
                scale(if population >= 4.0 { 1.0 } else { 0.0 }),
            ),
            (
                Profession::Liner,
                scale(if population >= 6.0 { 1.0 } else { 0.0 }),
            ),
            (
                Profession::Miner,
                scale(if population >= 1.0 { 1.0 } else { 0.0 }),
            ),
            (
                Profession::Smuggler,
                scale(if danger >= 2.0 { 1.0 } else { 0.4 }),
            ),
            (Profession::Pirate, scale(danger * 0.5)),
            (
                Profession::BountyHunter,
                scale(if danger >= 2.0 { 1.0 } else { 0.0 }),
            ),
            (Profession::Police, scale(1.0 + population * 0.15)),
            (
                Profession::Military,
                scale(if contested { 2.0 } else { 0.0 }),
            ),
        ]
    }

    /// Fill `system` and its neighbourhood to the density the system's
    /// population and danger call for. Newcomers are docked there already or
    /// on their way from a real neighbour (rule 1: nobody appears from
    /// nowhere just for the player).
    pub fn populate(&mut self, system: u32, now: f64, density: f64, world: &mut dyn World) {
        let mut systems = vec![system];
        systems.extend(
            world
                .neighbours(system, POPULATED_REACH)
                .into_iter()
                .take(10)
                .map(|(code, _)| code),
        );
        for code in systems {
            if self
                .populated
                .get(&code)
                .is_some_and(|when| now - when < 2.0 * DAY)
            {
                continue;
            }
            self.populated.insert(code, now);
            for (profession, wanted) in self.targets(code, density, world) {
                let have = self.presence(code, now, profession);
                for _ in have..wanted {
                    if self.roster.len() >= MAX_ROSTER {
                        return;
                    }
                    let arriving = profession != Profession::Police && self.roll(10) < 4;
                    let from = world
                        .neighbours(code, profession.range().max(6.0))
                        .first()
                        .map_or(code, |(neighbour, _)| *neighbour);
                    let location = if arriving && from != code {
                        let arrive = now + self.hours((0, 12));
                        Location::Transit {
                            from,
                            to: code,
                            depart: arrive - 0.5 * DAY,
                            arrive,
                        }
                    } else {
                        let until = now + self.hours(profession.dwell_hours());
                        Location::Present {
                            system: code,
                            until,
                            docked: profession.civilian(),
                        }
                    };
                    let id = self.create(profession, code, location, world);
                    if let Some(identity) = self.get_mut(id) {
                        identity.origin = from;
                        identity.destination = code;
                    }
                    // A freighter flies with two hired escorts (a convoy).
                    if profession == Profession::Freighter {
                        for _ in 0..2 {
                            let escort =
                                self.create(Profession::BountyHunter, code, location, world);
                            if let Some(identity) = self.get_mut(escort) {
                                identity.escort_of = Some(id);
                                identity.origin = from;
                                identity.destination = code;
                            }
                        }
                    }
                }
            }
        }
        self.prune(now);
    }

    /// Forget the long dead and keep the roster bounded.
    fn prune(&mut self, now: f64) {
        self.roster.retain(|identity| match identity.location {
            Location::Dead { when, .. } => now - when < 30.0 * DAY,
            _ => true,
        });
        if self.roster.len() > MAX_ROSTER {
            let extra = self.roster.len() - MAX_ROSTER;
            self.roster.drain(..extra);
        }
    }

    /// Run the off-screen galaxy up to `now`, at most [`EVENT_BUDGET`] events
    /// (the rest wait for the next call). `here` is the player's system: its
    /// arrivals are the bridge's (it spawns them), so they are left due.
    pub fn advance(&mut self, now: f64, here: u32, world: &mut dyn World) -> Vec<Event> {
        let start = self.events.len();
        let mut due: Vec<(f64, usize)> = self
            .roster
            .iter()
            .enumerate()
            .filter_map(|(index, identity)| {
                let when = identity.next_event()?;
                let ours = matches!(identity.location, Location::Transit { to, .. } if to == here);
                (when <= now && !ours).then_some((when, index))
            })
            .collect();
        due.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        due.truncate(EVENT_BUDGET);
        for (when, index) in due {
            self.step(index, when, world);
        }
        if self
            .roster
            .iter()
            .all(|identity| identity.next_event().is_none_or(|when| when > now))
        {
            self.clock = now;
        }
        self.events[start.min(self.events.len())..].to_vec()
    }

    /// One identity's due event at `when`.
    fn step(&mut self, index: usize, when: f64, world: &mut dyn World) {
        let identity = self.roster[index].clone();
        match identity.location {
            Location::Present { system, .. } => self.depart(index, system, when, world),
            Location::Transit { from, to, .. } => self.arrive(index, from, to, when, world),
            Location::Stranded { system, .. } => {
                let until = when + self.hours(identity.profession.dwell_hours());
                let entry = &mut self.roster[index];
                entry.model = 0;
                entry.hull = 100;
                entry.morale = 30;
                entry.location = Location::Present {
                    system,
                    until,
                    docked: true,
                };
                let text = format!("{} was rescued and has a new ship.", entry.commander);
                self.record(when, system, identity.id, EventKind::Rescued, text);
            }
            _ => {}
        }
    }

    /// A stay ends: patrols stay on, everyone else picks a real destination.
    fn depart(&mut self, index: usize, system: u32, when: f64, world: &mut dyn World) {
        let profession = self.roster[index].profession;
        // An escort leaves with its freighter, so it waits for it.
        if let Some(leader) = self.roster[index].escort_of {
            if let Some(Location::Transit { to, arrive, .. }) =
                self.get(leader).map(|leader| leader.location)
            {
                self.roster[index].location = Location::Transit {
                    from: system,
                    to,
                    depart: when,
                    arrive,
                };
                return;
            }
        }
        // A pirate where the police are may be caught (rule 5).
        if profession == Profession::Pirate && self.police_in(system) > 0 && self.roll(100) < 8 {
            let id = self.roster[index].id;
            let name = self.roster[index].callsign();
            let entry = &mut self.roster[index];
            entry.location = Location::Stranded {
                system,
                until: when + 20.0 * DAY,
            };
            entry.wealth /= 4;
            let text = format!("The police arrested {name}.");
            self.record(when, system, id, EventKind::Arrested, text);
            return;
        }
        let range = profession.range();
        let options: Vec<(u32, f64)> = if range > 0.0 {
            world.neighbours(system, range)
        } else {
            Vec::new()
        };
        if options.is_empty() {
            let until = when + self.hours(profession.dwell_hours());
            self.roster[index].location = Location::Present {
                system,
                until,
                docked: profession.civilian(),
            };
            return;
        }
        let pick = self.roll(options.len().min(8) as u32) as usize;
        let (to, distance) = options[pick];
        // A low tank detours to a star to scoop fuel first.
        let scoop = self.roster[index].fuel < 25;
        let travel = (0.3 + distance * 0.12) * DAY + if scoop { 0.25 * DAY } else { 0.0 };
        let good = self.roll(32) as u8;
        let tonnes = 5 + self.roll(60) as u16;
        let profit = self.roll(4_000);
        let entry = &mut self.roster[index];
        entry.origin = system;
        entry.destination = to;
        entry.fuel = if scoop {
            100
        } else {
            entry.fuel.saturating_sub((distance * 4.0) as u8)
        };
        if entry.profession.civilian() {
            entry.wealth = entry.wealth.saturating_add(profit);
            entry.cargo = Some(Cargo {
                good,
                tonnes,
                illegal: entry.profession == Profession::Smuggler,
            });
        }
        entry.location = Location::Transit {
            from: system,
            to,
            depart: when,
            arrive: when + travel,
        };
        let id = entry.id;
        let text = format!("{} left for {}.", entry.callsign(), world.name(to));
        self.record(when, system, id, EventKind::Departed, text);
        if scoop {
            let text = format!("{} scooped fuel on the way.", self.roster[index].callsign());
            self.record(when, system, id, EventKind::Scooped, text);
        }
    }

    /// A journey ends: off-screen piracy and bounty hunting are resolved by
    /// chance from the destination's danger and who is there.
    fn arrive(&mut self, index: usize, from: u32, to: u32, when: f64, world: &mut dyn World) {
        let info = world.info(to);
        let identity = self.roster[index].clone();
        let pirates: Vec<usize> = self
            .roster
            .iter()
            .enumerate()
            .filter(|(_, other)| {
                other.profession == Profession::Pirate
                    && matches!(other.location, Location::Present { system, .. } if system == to)
            })
            .map(|(i, _)| i)
            .collect();
        if identity.profession.civilian()
            && identity.escort_of.is_none()
            && !pirates.is_empty()
            && self.roll(100)
                < (info.danger * 4).min(40)
                    / if self.escorts_of(identity.id) > 0 {
                        3
                    } else {
                        1
                    }
        {
            let pirate = pirates[self.roll(pirates.len() as u32) as usize];
            let damage = 10 + self.roll(70) as u8;
            let value = identity.cargo.map_or(0, |c| u32::from(c.tonnes) * 60);
            {
                let robber = &mut self.roster[pirate];
                robber.wealth = robber.wealth.saturating_add(value);
                robber.offences = robber.offences.saturating_add(1);
                robber.bounty = robber.bounty.saturating_add(100 + value / 10);
            }
            let robber_name = self.roster[pirate].callsign();
            let victim = &mut self.roster[index];
            victim.cargo = None;
            victim.morale = victim.morale.saturating_sub(20);
            if damage >= victim.hull {
                // Rule 4: the crew eject rather than die, most of the time.
                victim.hull = 0;
                victim.wealth /= 2;
                let ejected = self.rng.bounded(10) < 8;
                let victim = &mut self.roster[index];
                let name = victim.callsign();
                if ejected {
                    victim.location = Location::Stranded {
                        system: to,
                        until: when + 2.0 * DAY,
                    };
                    let text = format!("{name} was shot up by {robber_name}; the crew ejected.");
                    self.record(when, to, identity.id, EventKind::Ejected, text);
                } else {
                    victim.location = Location::Dead { system: to, when };
                    let text = format!("{name} was destroyed by {robber_name}.");
                    self.record(when, to, identity.id, EventKind::Destroyed, text);
                }
                return;
            }
            victim.hull -= damage;
            let name = victim.callsign();
            let text = format!(
                "{name} was robbed by {robber_name} arriving from {}.",
                world.name(from)
            );
            self.record(when, to, identity.id, EventKind::Robbed, text);
        }
        // A hunter arriving where a wanted pirate is may collect (rule 6).
        if identity.profession == Profession::BountyHunter && identity.escort_of.is_none() {
            if let Some(&target) = pirates.iter().find(|i| self.roster[**i].bounty > 0) {
                if self.roll(100) < 30 {
                    let bounty = self.roster[target].bounty;
                    let target_name = self.roster[target].callsign();
                    let target_id = self.roster[target].id;
                    self.roster[target].location = Location::Dead { system: to, when };
                    let hunter = &mut self.roster[index];
                    hunter.wealth = hunter.wealth.saturating_add(bounty);
                    hunter.kills += 1;
                    let text = format!(
                        "{} claimed {bounty} credits for {target_name}.",
                        hunter.callsign()
                    );
                    self.record(when, to, target_id, EventKind::BountyClaimed, text);
                }
            }
        }
        let profession = identity.profession;
        let until = when + self.hours(profession.dwell_hours());
        let entry = &mut self.roster[index];
        entry.location = Location::Present {
            system: to,
            until,
            docked: profession.civilian(),
        };
        if profession.civilian() {
            entry.hull = 100;
            entry.morale = entry.morale.saturating_add(10).min(100);
        }
        let text = format!("{} arrived from {}.", entry.callsign(), world.name(from));
        self.record(when, to, identity.id, EventKind::Arrived, text);
    }

    fn police_in(&self, system: u32) -> usize {
        self.roster
            .iter()
            .filter(|identity| {
                matches!(
                    identity.profession,
                    Profession::Police | Profession::Military
                ) && identity.location.system() == Some(system)
            })
            .count()
    }

    fn escorts_of(&self, id: u64) -> usize {
        self.roster
            .iter()
            .filter(|identity| identity.escort_of == Some(id) && identity.alive())
            .count()
    }

    /// The identities in transit to `system` whose arrival is due by `now`
    /// (the bridge spawns them).
    pub fn arrivals_due(&self, system: u32, now: f64) -> Vec<u64> {
        self.roster
            .iter()
            .filter(|identity| {
                matches!(identity.location, Location::Transit { to, arrive, .. } if to == system && arrive <= now)
            })
            .map(|identity| identity.id)
            .collect()
    }

    /// An arrival the bridge could not spawn (the ship cap): it docks off-screen.
    pub fn arrive_unseen(&mut self, id: u64, now: f64, world: &mut dyn World) {
        if let Some(index) = self.roster.iter().position(|identity| identity.id == id) {
            if let Location::Transit { from, to, .. } = self.roster[index].location {
                self.arrive(index, from, to, now, world);
            }
        }
    }

    /// A short report for the debug inspector.
    pub fn describe(&self, id: u64, world: &mut dyn World) -> Vec<String> {
        let Some(identity) = self.get(id) else {
            return vec![format!("Identity {id} is not in the roster.")];
        };
        let cargo = identity.cargo.map_or_else(
            || "none".to_owned(),
            |c| {
                format!(
                    "{} t of good {}{}",
                    c.tonnes,
                    c.good,
                    if c.illegal { " (illegal)" } else { "" }
                )
            },
        );
        vec![
            format!(
                "#{} {} ({}), {} of {}",
                identity.id,
                identity.commander,
                identity.registration,
                identity.profession.label(),
                ["no allegiance", "the Empire", "the Federation"]
                    [usize::from(identity.allegiance.min(2))],
            ),
            format!(
                "Journey {} -> {}; cargo {cargo}; wealth {} cr",
                world.name(identity.origin),
                world.name(identity.destination),
                identity.wealth
            ),
            format!(
                "Morale {} hull {} fuel {}; record {} offences, bounty {} cr; likes you {}",
                identity.morale,
                identity.hull,
                identity.fuel,
                identity.offences,
                identity.bounty,
                identity.reputation
            ),
            format!(
                "Spawned for {:?}; kills {}; escort of {:?}",
                identity.spawn_reason, identity.kills, identity.escort_of
            ),
        ]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A line of systems 1..=8, 4 ly apart; 1 and 2 Imperial, the rest Federal.
    pub struct Line;

    impl World for Line {
        fn info(&mut self, code: u32) -> SystemInfo {
            SystemInfo {
                inhabited: code != 5,
                population: code % 6,
                danger: code % 4,
                allegiance: if code <= 2 { 1 } else { 2 },
            }
        }
        fn neighbours(&mut self, code: u32, reach: f64) -> Vec<(u32, f64)> {
            (1..=8u32)
                .filter(|other| *other != code && *other != 5)
                .map(|other| (other, f64::from(other.abs_diff(code)) * 4.0))
                .filter(|(_, distance)| *distance <= reach)
                .collect()
        }
        fn person(&mut self, seed: u32) -> String {
            format!("P{}", seed % 1000)
        }
        fn registration(&mut self, seed: u32) -> String {
            format!("R-{}", seed % 1000)
        }
        fn name(&mut self, code: u32) -> String {
            format!("S{code}")
        }
    }

    #[test]
    fn the_director_is_deterministic_and_journeys_go_somewhere_real() {
        let run = || {
            let mut director = Director::new(1234, 0.0);
            director.populate(3, 0.0, 1.0, &mut Line);
            let mut events = Vec::new();
            for hour in 1..=240 {
                events.extend(director.advance(f64::from(hour) * 3600.0, 99, &mut Line));
            }
            (director, events)
        };
        let (a, events_a) = run();
        let (b, events_b) = run();
        assert_eq!(a, b, "same seed and clock, same galaxy");
        assert_eq!(events_a, events_b);
        assert!(!a.roster.is_empty());
        assert!(events_a.iter().any(|e| e.kind == EventKind::Departed));
        assert!(events_a.iter().any(|e| e.kind == EventKind::Arrived));
        // Rule 2: every civilian in transit goes to a real, inhabited system.
        for identity in a.roster.iter().filter(|i| i.profession.civilian()) {
            if let Location::Transit { to, .. } = identity.location {
                assert_ne!(to, 5, "the empty system is never a destination");
                assert!((1..=8).contains(&to));
            }
        }
        // Police stay at home.
        for identity in a
            .roster
            .iter()
            .filter(|i| i.profession == Profession::Police)
        {
            assert!(!matches!(identity.location, Location::Transit { .. }));
        }
    }

    #[test]
    fn a_long_gap_catches_up_within_the_budget_and_arrivals_here_wait() {
        let mut director = Director::new(7, 0.0);
        director.populate(3, 0.0, 1.75, &mut Line);
        // A save-and-load gap of thirty days runs over several calls.
        let mut calls = 0;
        loop {
            director.advance(30.0 * DAY, 3, &mut Line);
            calls += 1;
            let pending = director.roster.iter().any(|i| {
                i.next_event().is_some_and(|when| when <= 30.0 * DAY)
                    && !matches!(i.location, Location::Transit { to: 3, .. })
            });
            if !pending || calls > 50 {
                break;
            }
        }
        assert!(calls <= 50);
        // Arrivals into the player's system are left for the bridge.
        for id in director.arrivals_due(3, 30.0 * DAY) {
            assert!(matches!(
                director.get(id).unwrap().location,
                Location::Transit { to: 3, .. }
            ));
        }
    }

    #[test]
    fn the_radio_is_rate_limited_and_never_repeats_itself() {
        let mut radio = Radio {
            now: 10.0,
            ..Radio::default()
        };
        assert!(radio.say(1, "a".into(), false, Reach::System).is_some());
        radio.now = 11.0;
        assert!(
            radio.say(2, "b".into(), false, Reach::System).is_none(),
            "global gap"
        );
        assert!(
            radio.say(2, "mayday".into(), true, Reach::System).is_some(),
            "urgent"
        );
        radio.now = 20.0;
        assert!(
            radio.say(1, "c".into(), false, Reach::System).is_none(),
            "per-ship cooldown"
        );
        assert!(
            radio.say(3, "a".into(), false, Reach::System).is_none(),
            "repeat"
        );
        radio.now = 200.0;
        assert!(radio.say(3, "a".into(), false, Reach::System).is_some());
    }

    #[test]
    fn the_radio_is_only_heard_in_range() {
        let mut radio = Radio::default();
        radio.listen([0; 3]);
        radio.place(1, [40_000_000, 0, 0]);
        radio.place(2, [300_000_000, 0, 0]);
        radio.place(3, [5_000_000_000, 0, 0]);
        assert!(radio.heard(1, Reach::Near));
        assert!(!radio.heard(2, Reach::Near), "ship talk 300 km away");
        assert!(radio.heard(2, Reach::Local));
        assert!(!radio.heard(3, Reach::Local), "a port's traffic far away");
        assert!(radio.heard(3, Reach::System), "a mayday");
        assert!(!radio.heard(9, Reach::Near), "no known position");
        radio.now = 10.0;
        // A line nobody hears spends no limits: the next one still goes out.
        assert!(radio
            .say(3, "docking".into(), false, Reach::Local)
            .is_none());
        assert!(radio.say(1, "hello".into(), false, Reach::Near).is_some());
    }
}
