//! What a station's screens show: the facts about the place and what is on sale there,
//! read from the game without changing it, and the running order of the spots.

use super::cargo::Cargo;
use super::welcome::{Backdrop, Craft, Faction, Globe};
use super::{adverts, welcome};
use crate::model_viewer::ModelViewer;
use crate::navigation::{allegiance_and_tech, Kind, Navigator};
use ffe_content::VerifiedCache;
use ffe_core::hyperspace::HYDROGEN;
use ffe_core::market::{GOODS, ILLEGAL};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

/// How many cheap goods are advertised, and how many ship and news spots a round holds.
const FEATURED: usize = 3;
/// How many of the dearest hulls take turns in those ship spots.
const SHIP_POOL: usize = 6;

/// A story from one of the galaxy's journals.
#[derive(Clone, Debug, PartialEq)]
pub struct News {
    pub journal: String,
    pub headline: String,
    /// The story's opening.
    pub text: String,
}

impl News {
    /// A story from the journal's own text, its layout codes and line breaks taken out.
    pub fn new(journal: &str, headline: &str, body: &str) -> Self {
        let clean = |text: &str| {
            let spaced: String = text
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            spaced.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        Self {
            journal: clean(journal),
            headline: clean(headline),
            text: clean(body),
        }
    }
}

/// A hull in the yard's stock.
#[derive(Clone, Debug, PartialEq)]
pub struct ShipSale {
    pub model: u32,
    pub name: String,
    /// The shipyard screen's cost, in whole credits.
    pub price: u32,
    pub cargo: u16,
    pub guns: u8,
    pub missiles: u16,
    /// The ship's own shape, from the game's model: shown when it has no art.
    pub hull: Vec<[[f32; 3]; 4]>,
}

/// A commodity on the station's market.
#[derive(Clone, Debug, PartialEq)]
pub struct Deal {
    pub name: String,
    /// The market screen's price, in tenths of a credit.
    pub price: i32,
    /// Tonnes on sale.
    pub stock: i32,
}

/// Everything the station's screens have to say.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub station: String,
    pub system: String,
    pub faction: Faction,
    /// The system's technology level, danger and population, which with the faction and
    /// the seed choose how the station looks.
    pub tech: u16,
    pub danger: u32,
    pub population: u32,
    pub globe: Globe,
    /// An orbital station, shown turning; a port on the ground is marked on its world.
    pub orbital: bool,
    /// The station's model number.
    pub model: u32,
    pub seed: u32,
    pub day: u32,
    /// The station's own shape, from the game's model: shown when it has no art.
    pub hull: Vec<[[f32; 3]; 4]>,
    /// Every different hull on sale, the dearest first.
    pub ships: Vec<ShipSale>,
    /// The cheapest legal goods in stock other than hydrogen, the cheapest first.
    pub deals: Vec<Deal>,
    /// Hydrogen fuel, when this system trades it openly.
    pub fuel: Option<Deal>,
    /// Stories from the journals' current issues.
    pub news: Vec<News>,
    /// What this was read for: it is read again when any of it changes.
    key: [i64; 4],
}

/// The different hulls, the dearest first.
fn dearest(mut ships: Vec<ShipSale>) -> Vec<ShipSale> {
    ships.retain(|ship| ship.price > 0 && !ship.name.contains("Unknown"));
    ships.sort_by_key(|ship| (std::cmp::Reverse(ship.price), ship.model));
    ships.dedup_by_key(|ship| ship.model);
    ships
}

/// The cheapest [`FEATURED`] goods.
fn cheapest(mut goods: Vec<Deal>) -> Vec<Deal> {
    goods.retain(|good| good.price > 0 && good.stock > 0);
    goods.sort_by_key(|good| good.price);
    goods.truncate(FEATURED);
    goods
}

impl Channel {
    fn key_of(nav: &Navigator, index: usize, wallet: [i64; 2]) -> [i64; 4] {
        [
            i64::from(nav.current_system_code()) << 16 | index as i64,
            i64::from(nav.day()),
            wallet[0],
            wallet[1],
        ]
    }

    /// Whether this is still the channel of station `index`: the same station, day, ship
    /// and cash.
    pub fn is_current(&self, nav: &Navigator, index: usize, wallet: [i64; 2]) -> bool {
        self.key == Self::key_of(nav, index, wallet)
    }

    /// The channel of station `index`, with the journals' `news`. Nothing in `nav` is
    /// changed.
    pub fn tune(
        nav: &Navigator,
        cache: &VerifiedCache,
        index: usize,
        wallet: [i64; 2],
        models: Option<&ModelViewer>,
        news: Vec<News>,
    ) -> Option<Arc<Self>> {
        let code = nav.current_system_code();
        let key = Self::key_of(nav, index, wallet);
        let market = cache
            .asset("base:world/system-tables")
            .and_then(|bytes| ffe_core::galaxy::Tables::new(bytes).ok())
            .map(|tables| tables.market(code));
        let (danger, population) = market.map_or((0, 5), |m| (m.danger, m.population));
        let body = nav.bodies.get(index)?;
        let world = body.parent.and_then(|i| nav.bodies.get(i));
        let orbital = body.kind == Kind::Station;
        let likeness = |model: u32| {
            models.map_or_else(Vec::new, |models| {
                crate::modern_station::station_hull(models, model)
            })
        };

        let ships = dearest(
            nav.hulls_on_sale(cache, index)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(model, seed)| ffe_core::shipyard::row(model, model, None, seed))
                .map(|row| ShipSale {
                    model: row.model,
                    name: row.name.to_owned(),
                    price: row.price,
                    cargo: row.cargo,
                    guns: u8::try_from(row.gun_mounts).unwrap_or(0),
                    missiles: row.missiles,
                    hull: Vec::new(),
                })
                .collect(),
        )
        .into_iter()
        .enumerate()
        .map(|(rank, ship)| ShipSale {
            // A likeness serves only where there is no art at all, for the dearest few.
            hull: if rank < SHIP_POOL {
                likeness(ship.model)
            } else {
                Vec::new()
            },
            ..ship
        })
        .collect();

        let mut goods = Vec::new();
        let mut fuel = None;
        if let (Ok(flags), Ok(market), Some(tables)) = (
            nav.stock_flags(cache),
            nav.market_now(cache, index),
            nav.market_tables(),
        ) {
            for good in (0..GOODS).filter(|&good| flags[good] & ILLEGAL == 0) {
                let entry = market.market.entries[good];
                let deal = Deal {
                    name: tables.name(good).unwrap_or("Goods").to_owned(),
                    price: entry.price,
                    stock: entry.stock,
                };
                if good == HYDROGEN {
                    fuel = (deal.price > 0).then_some(deal);
                } else {
                    goods.push(deal);
                }
            }
        }

        Some(Arc::new(Self {
            station: body.name.clone(),
            system: nav.system_name().to_owned(),
            faction: Faction::of(allegiance_and_tech(cache, code).0),
            tech: allegiance_and_tech(cache, code).1,
            danger,
            population,
            globe: world.map_or(Globe::Rock, |world| {
                Globe::of(world.inner_radius, world.temperature)
            }),
            orbital,
            model: body.model,
            seed: body.seed,
            day: nav.day(),
            hull: if orbital {
                likeness(body.model)
            } else {
                Vec::new()
            },
            ships,
            deals: cheapest(goods),
            fuel,
            news,
            key,
        }))
    }

    /// A channel made up from its parts, for tests and test pictures.
    #[doc(hidden)]
    pub fn sample(station: &str, system: &str, faction: Faction, globe: Globe) -> Self {
        Self {
            station: station.into(),
            system: system.into(),
            faction,
            globe,
            orbital: true,
            model: 74,
            seed: 12_345,
            tech: 120,
            danger: 0,
            population: 6,
            day: 1,
            hull: Vec::new(),
            ships: Vec::new(),
            deals: Vec::new(),
            fuel: None,
            news: Vec::new(),
            key: [0; 4],
        }
    }

    /// Whether `other` is about the same station.
    fn same_place(&self, other: &Self) -> bool {
        self.station == other.station && self.system == other.system
    }
}

/// One item of the programme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    Welcome,
    /// One of [`Channel::ships`].
    Ship(usize),
    /// One of [`Channel::deals`].
    Deal(usize),
    Fuel,
    /// One of [`Channel::news`].
    News(usize),
}

impl Spot {
    /// Every spot is as long as every other, so that the two screens change together and
    /// never meet on one item.
    pub(crate) fn seconds(self) -> f32 {
        welcome::SECONDS
    }
}

/// A number for `round` and `salt` at this station today. Presentation only: no game
/// random numbers are drawn.
fn stirred(channel: &Channel, round: u32, salt: u32) -> u32 {
    let mut h = channel.seed
        ^ channel.day.wrapping_mul(0x9e37_79b9)
        ^ round.wrapping_mul(0x85eb_ca6b)
        ^ (salt << 24);
    h = (h ^ (h >> 16)).wrapping_mul(0x045d_9f3b);
    h ^ (h >> 16)
}

/// `list` in an order set by `seed`.
fn shuffled<T>(mut list: Vec<T>, mut seed: u32) -> Vec<T> {
    for i in (1..list.len()).rev() {
        seed = seed.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        list.swap(i, (seed >> 16) as usize % (i + 1));
    }
    list
}

/// The spots of one round, `ships` being the hulls that take turns. Every round is as
/// long as the first.
fn running_order(channel: &Channel, ships: &[usize], round: u32) -> Vec<Spot> {
    let ships = shuffled(ships.to_vec(), stirred(channel, round, 1));
    let news = shuffled(
        (0..channel.news.len()).collect(),
        stirred(channel, round, 2),
    );
    let mut order = Vec::new();
    for turn in 0..FEATURED {
        order.extend(ships.get(turn).map(|&item| Spot::Ship(item)));
        order.extend(news.get(turn).map(|&item| Spot::News(item)));
        order.extend((turn < channel.deals.len()).then_some(Spot::Deal(turn)));
        if turn == 0 {
            order.extend(channel.fuel.is_some().then_some(Spot::Fuel));
        }
    }
    // The first round runs as listed; later ones come in any order.
    if round == 0 {
        order
    } else {
        shuffled(order, stirred(channel, round, 3))
    }
}

/// How often the left screen comes back to the welcome: every so many spots, from the
/// first.
const WELCOME_EVERY: usize = 4;

/// What `screen` shows `seconds` after the programme began: the spot, how far into it,
/// and how many times the programme has been round. The screens run half a round apart,
/// and the left one keeps coming back to the welcome.
pub(crate) fn on_air(
    channel: &Channel,
    ships: &[usize],
    seconds: f32,
    screen: usize,
) -> (Spot, f32, u32) {
    let length = welcome::SECONDS;
    let slot = (seconds.max(0.0) / length) as usize;
    let into = seconds.max(0.0) - slot as f32 * length;
    let count = running_order(channel, ships, 0).len();
    let round = (slot / count.max(1)) as u32;
    if count == 0 || (screen == 0 && slot % WELCOME_EVERY == 0) {
        return (Spot::Welcome, into, round);
    }
    let order = running_order(channel, ships, round);
    let at = slot % count + screen * (count / ffe_render::SCREENS);
    (order[at % count], into, round)
}

/// A choice among `count`, the same for as long as a spot is on and different the next
/// time round.
pub(crate) fn choice(channel: &Channel, spot: Spot, round: u32, count: usize) -> usize {
    let (kind, item) = match spot {
        Spot::Welcome => (0, 0),
        Spot::Ship(item) => (1, item),
        Spot::Deal(item) => (2, item),
        Spot::Fuel => (3, 0),
        Spot::News(item) => (4, item),
    };
    let h = stirred(channel, 0, kind + 8);
    // Neighbouring items and rounds step through the list rather than repeat.
    (h as usize % count + item + round as usize * 3) % count
}

/// The art the screens can show.
pub(crate) trait Art {
    /// Whether there is art for `model`, without preparing it.
    fn has(&mut self, model: u32) -> bool;
    /// `model`'s art, ready to draw.
    fn craft(&mut self, model: u32) -> Option<Craft>;
    /// The bought boxes and containers, where there are any.
    fn cargo(&mut self) -> Option<Arc<Cargo>> {
        None
    }
}

/// The hulls that take turns: the dearest with art of their own, or, where there is no art
/// at all, simply the dearest.
fn pool(channel: &Channel, art: &mut dyn Art) -> Vec<usize> {
    let with_art: Vec<usize> = (0..channel.ships.len())
        .filter(|&item| art.has(channel.ships[item].model))
        .take(SHIP_POOL)
        .collect();
    if with_art.is_empty() {
        (0..channel.ships.len().min(SHIP_POOL)).collect()
    } else {
        with_art
    }
}

/// One screen's state.
#[derive(Default)]
struct Shown {
    drawn: f32,
    backdrop: Option<(Spot, u32, Arc<Backdrop>)>,
}

/// Plays a channel into pictures for the screens.
#[derive(Default)]
pub(crate) struct Player {
    channel: Option<Arc<Channel>>,
    ships: Vec<usize>,
    started: f32,
    screens: [Shown; ffe_render::SCREENS],
    /// The models shown so far, by number.
    crafts: HashMap<u32, Arc<Craft>>,
    /// Which programme the pictures belong to: an older one's are not shown.
    programme: u32,
    /// The thread that draws the window's pictures, and whether it has one in hand.
    worker: Option<Worker>,
    busy: bool,
}

/// How long between one screen's pictures.
const PERIOD: f32 = 1.0 / 30.0;

/// A screen's number, its scene and its lettering.
pub(crate) type Picture = (usize, ffe_render::Scene, Vec<u8>);

/// All that one picture is drawn from.
struct Job {
    screen: usize,
    programme: u32,
    channel: Arc<Channel>,
    spot: Spot,
    into: f32,
    round: u32,
    backdrop: Arc<Backdrop>,
    craft: Option<Arc<Craft>>,
    cargo: Option<Arc<Cargo>>,
}

impl Job {
    fn picture(&self) -> Picture {
        let (channel, into) = (&*self.channel, self.into);
        let craft = self.craft.as_deref();
        match self.spot {
            Spot::Welcome => (
                self.screen,
                welcome::scene(channel, into, &self.backdrop, craft),
                welcome::art(channel, into),
            ),
            spot => (
                self.screen,
                adverts::scene(
                    channel,
                    spot,
                    into,
                    &self.backdrop,
                    craft,
                    self.cargo.as_deref(),
                ),
                adverts::art(channel, spot, into, self.round),
            ),
        }
    }
}

/// A thread drawing one picture at a time, so that the game does not wait for it.
struct Worker {
    jobs: Sender<Job>,
    done: Receiver<(u32, Picture)>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (jobs, wanted) = std::sync::mpsc::channel::<Job>();
        let (drawn, done) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("station screens".into())
            .spawn(move || {
                for job in wanted {
                    if drawn.send((job.programme, job.picture())).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, done })
    }
}

impl Player {
    /// The pictures to show at `time` on the view's clock: both screens' when the
    /// programme changes, otherwise at most one, for the screen that has waited longest.
    /// `live` is the game's window, whose pictures after the first are drawn on their own
    /// thread and shown the next frame.
    pub(crate) fn pictures(
        &mut self,
        channel: &Arc<Channel>,
        time: f32,
        art: &mut dyn Art,
        live: bool,
    ) -> Vec<Picture> {
        let screens = usize::from(channel.style().screens).min(ffe_render::SCREENS);
        let arrived = self
            .channel
            .as_ref()
            .is_none_or(|old| !old.same_place(channel));
        if arrived {
            self.crafts.clear();
            self.screens = Default::default();
            self.started = time;
        }
        if arrived || self.channel.as_ref() != Some(channel) {
            self.programme = self.programme.wrapping_add(1);
            self.ships = pool(channel, art);
            self.channel = Some(channel.clone());
            for screen in &mut self.screens {
                screen.backdrop = None;
            }
            return (0..screens)
                .filter_map(|screen| self.job(channel, screen, time, art))
                .map(|job| job.picture())
                .collect();
        }
        let mut pictures = Vec::new();
        if let Some(worker) = &self.worker {
            while let Ok((programme, picture)) = worker.done.try_recv() {
                self.busy = false;
                if programme == self.programme {
                    pictures.push(picture);
                }
            }
        }
        let due = (0..screens)
            .min_by(|&a, &b| self.screens[a].drawn.total_cmp(&self.screens[b].drawn))
            .filter(|&screen| !(0.0..PERIOD * 0.9).contains(&(time - self.screens[screen].drawn)));
        if live && self.worker.is_none() {
            self.worker = Worker::start();
        }
        if let Some(screen) = due.filter(|_| !(live && self.busy)) {
            if let Some(job) = self.job(channel, screen, time, art) {
                match self.worker.as_ref().filter(|_| live) {
                    // A thread that has gone is started again next time.
                    Some(worker) => match worker.jobs.send(job) {
                        Ok(()) => self.busy = true,
                        Err(_) => self.worker = None,
                    },
                    None => pictures.push(job.picture()),
                }
            }
        }
        pictures
    }

    /// What is needed to draw `screen` at `time`.
    fn job(
        &mut self,
        channel: &Arc<Channel>,
        screen: usize,
        time: f32,
        art: &mut dyn Art,
    ) -> Option<Job> {
        let (spot, into, round) = on_air(channel, &self.ships, time - self.started, screen);
        let shown = &mut self.screens[screen];
        shown.drawn = time;
        if shown
            .backdrop
            .as_ref()
            .is_none_or(|(was, turn, _)| (*was, *turn) != (spot, round))
        {
            let backdrop = match spot {
                Spot::Welcome => Backdrop::new(channel),
                _ => adverts::backdrop(channel, spot, round),
            };
            shown.backdrop = Some((spot, round, Arc::new(backdrop)));
        }
        let backdrop = shown.backdrop.as_ref()?.2.clone();
        let model = match spot {
            Spot::Welcome if channel.orbital => Some((channel.model, &channel.hull)),
            Spot::Ship(item) => channel.ships.get(item).map(|ship| (ship.model, &ship.hull)),
            _ => None,
        };
        let craft = model.map(|(model, hull)| {
            let paint = match spot {
                Spot::Ship(_) => adverts::paint(model),
                _ => welcome::PLATE,
            };
            self.crafts
                .entry(model)
                .or_insert_with(|| {
                    Arc::new(
                        art.craft(model)
                            .unwrap_or_else(|| welcome::hulled(hull, model, paint)),
                    )
                })
                .clone()
        });
        Some(Job {
            screen,
            programme: self.programme,
            channel: channel.clone(),
            spot,
            into,
            round,
            backdrop,
            craft,
            cargo: art.cargo(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ship(model: u32, name: &str, price: u32) -> ShipSale {
        ShipSale {
            model,
            name: name.into(),
            price,
            cargo: 10,
            guns: 1,
            missiles: 2,
            hull: Vec::new(),
        }
    }

    fn deal(name: &str, price: i32, stock: i32) -> Deal {
        Deal {
            name: name.into(),
            price,
            stock,
        }
    }

    #[test]
    fn the_dearest_hulls_and_cheapest_goods_are_featured() {
        let ships = dearest(vec![
            ship(20, "Falcon", 16_000),
            ship(60, "Puma", 954_000),
            ship(60, "Puma", 954_000),
            ship(17, "Unknown", 9_000_000),
            ship(30, "Adder", 73_000),
            ship(23, "Eagle", 50_000),
        ]);
        let names: Vec<_> = ships.iter().map(|ship| ship.name.as_str()).collect();
        assert_eq!(names, ["Puma", "Adder", "Eagle", "Falcon"]);
        let goods = cheapest(vec![
            deal("Computers", 900, 5),
            deal("Water", 3, 40),
            deal("Gone", 1, 0),
            deal("Rubbish", -20, 8),
            deal("Grain", 20, 9),
            deal("Food", 45, 2),
        ]);
        let names: Vec<_> = goods.iter().map(|good| good.name.as_str()).collect();
        assert_eq!(names, ["Water", "Grain", "Food"]);
    }

    fn busy() -> Channel {
        let mut channel = Channel::sample("Dock", "Sol", Faction::Federation, Globe::Living);
        channel.ships = (0..8).map(|k| ship(20 + k, "Ship", 100 - k)).collect();
        channel.deals = vec![deal("Water", 3, 1), deal("Grain", 4, 1)];
        channel.fuel = Some(deal("Hydrogen Fuel", 12, 0));
        channel.news = vec![News::new("Times", "One", "Body"); 5];
        channel
    }

    #[test]
    fn the_two_screens_never_show_the_same_item() {
        let channel = busy();
        let ships = [0, 1, 2, 3, 4, 5];
        let count = running_order(&channel, &ships, 0).len();
        assert_eq!(count, 3 + 3 + 2 + 1);
        // The left screen opens with the welcome and keeps coming back to it.
        for slot in 0..count * 3 {
            let at = (slot as f32 + 0.5) * welcome::SECONDS;
            let left = on_air(&channel, &ships, at, 0).0;
            assert_eq!(
                left == Spot::Welcome,
                slot % WELCOME_EVERY == 0,
                "slot {slot}"
            );
            assert_ne!(on_air(&channel, &ships, at, 1).0, Spot::Welcome);
        }
        let bare = Channel::sample("Dock", "Sol", Faction::Federation, Globe::Living);
        assert_eq!(on_air(&bare, &[], 3.0, 1).0, Spot::Welcome);
        let mut seen = Vec::new();
        for slot in 0..count * 12 {
            let at = (slot as f32 + 0.5) * welcome::SECONDS;
            let a = on_air(&channel, &ships, at, 0);
            let b = on_air(&channel, &ships, at, 1);
            assert_ne!(a.0, b.0, "slot {slot}");
            assert_eq!(a.2, (slot / count) as u32);
            seen.push(a.0);
        }
        // Over the rounds every hull in the pool has its turn, and the order changes.
        for item in ships {
            assert!(seen.contains(&Spot::Ship(item)), "{item}");
        }
        assert_ne!(seen[..count], seen[count..count * 2]);
    }

    #[test]
    fn only_hulls_with_art_take_turns_where_there_is_art() {
        struct Some9(Vec<u32>);
        impl Art for Some9 {
            fn has(&mut self, model: u32) -> bool {
                self.0.contains(&model)
            }
            fn craft(&mut self, _: u32) -> Option<Craft> {
                None
            }
        }
        let channel = busy();
        assert_eq!(pool(&channel, &mut Some9(vec![22, 25])), [2, 5]);
        assert_eq!(pool(&channel, &mut Some9(Vec::new())), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_story_is_one_clean_line_and_words_hold_while_a_spot_is_on() {
        let story = News::new("Federal  Times", "Big\rNews", "One\nand\u{1} two. ");
        assert_eq!(
            [story.journal, story.headline, story.text],
            ["Federal Times", "Big News", "One and two."]
        );
        let channel = busy();
        let first = choice(&channel, Spot::Deal(0), 0, 8);
        assert_eq!(first, choice(&channel, Spot::Deal(0), 0, 8));
        assert_ne!(first, choice(&channel, Spot::Deal(0), 1, 8));
        assert_ne!(first, choice(&channel, Spot::Deal(1), 0, 8));
    }
}
