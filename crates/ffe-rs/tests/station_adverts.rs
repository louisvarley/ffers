//! The station screens' adverts against the station's own shipyard and market screens.

use ffe_rs::enhancements::station_interiors::{Channel, News};
use ffe_rs::flight::{Flight, Mode};
use ffe_rs::navigation::{Kind, Navigator};

fn cache() -> ffe_content::VerifiedCache {
    ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
        .unwrap()
}

/// Every station and starport of the starting system, today and ten days on: each price
/// and stock advertised is the one its screen then shows.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn the_adverts_quote_the_station_screens() {
    let cache = cache();
    let state = Flight::default();
    let ports: Vec<usize> = Navigator::new(&cache)
        .unwrap()
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, body)| matches!(body.kind, Kind::Station | Kind::Starport))
        .map(|(index, _)| index)
        .collect();
    assert!(!ports.is_empty());
    let (mut ships, mut deals, mut fuel) = (0, 0, 0);
    for &port in &ports {
        let mut nav = Navigator::new(&cache).unwrap();
        for later in [0.0, 10.0] {
            nav.advance(&cache, later * 86_400.0);
            // Looking first, as the bay does before any screen is opened.
            let channel = Channel::tune(&nav, &cache, port, [0, 0], None, Vec::new()).unwrap();
            let rows = nav
                .station_offers(&cache, port)
                .unwrap()
                .rows(state.ship, None);
            for ship in &channel.ships {
                assert!(
                    rows.iter()
                        .any(|row| row.model == ship.model && row.price == ship.price),
                    "{}: {} at {}",
                    channel.station,
                    ship.name,
                    ship.price
                );
                ships += 1;
            }
            let listing = ffe_rs::trade::listing(&mut nav, &cache, port, &state).unwrap();
            for deal in channel.deals.iter().chain(&channel.fuel) {
                let row = listing.iter().find(|row| row.name == deal.name).unwrap();
                assert_eq!(
                    (row.price, row.stock),
                    (deal.price, deal.stock),
                    "{}: {}",
                    channel.station,
                    deal.name
                );
            }
            deals += channel.deals.len();
            fuel += usize::from(channel.fuel.is_some());
            // And the screens read the same after they have been opened.
            let again = Channel::tune(&nav, &cache, port, [0, 0], None, Vec::new()).unwrap();
            assert_eq!(again, channel);
            println!(
                "{} day {}: ships {:?} deals {:?} fuel {:?}",
                channel.station,
                channel.day,
                channel
                    .ships
                    .iter()
                    .map(|ship| (&ship.name, ship.price))
                    .collect::<Vec<_>>(),
                channel
                    .deals
                    .iter()
                    .map(|deal| (&deal.name, deal.price))
                    .collect::<Vec<_>>(),
                channel.fuel.as_ref().map(|deal| (deal.price, deal.stock)),
            );
        }
    }
    assert!(ships > 0 && deals > 0 && fuel > 0, "{ships} {deals} {fuel}");
}

/// A new game's journals give the screens their news, and reading it leaves the flight,
/// the navigator and the shared random pair exactly as they were.
#[test]
#[ignore = "Local-only: needs the content cache (FFE_WORLD_CACHE)"]
fn reading_the_news_changes_nothing() {
    let cache = cache();
    let assets = ffe_rs::scripts::Assets::load(&cache).expect("cache v33");
    let messages =
        ffe_core::message_strings::Messages::new(cache.asset("base:text/messages").unwrap())
            .unwrap();
    let mut nav = Navigator::new_game(&cache, 0).unwrap();
    let station = nav.docked.expect("the new game starts docked");
    let mut state = Flight {
        mode: Mode::Docked,
        ..Flight::default()
    };
    ffe_rs::scripts::with_all(&mut state, &mut nav, &cache, |scripts, hooks, _| {
        *scripts = Some(ffe_rs::scripts::new_game(&assets, hooks, true).unwrap());
    });
    let before = (
        state.clone(),
        format!("{:?}", nav.save_state()),
        format!("{:?}", nav.random),
    );
    let stories = ffe_rs::scripts::headlines(
        &state, &mut nav, &cache, station, &assets, &messages, "Jameson",
    );
    assert!(state == before.0, "the flight changed");
    assert_eq!(format!("{:?}", nav.save_state()), before.1);
    assert_eq!(format!("{:?}", nav.random), before.2);
    assert!(!stories.is_empty());
    for (journal, headline, body) in &stories {
        let story = News::new(journal, headline, body);
        println!("{} | {} | {}", story.journal, story.headline, story.text);
        assert!(!story.headline.is_empty() && !story.text.is_empty());
        assert!(!story.headline.contains('[') && !story.text.contains('['));
    }
}
