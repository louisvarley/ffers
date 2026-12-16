//! Local-only: London's bulletin board shows no blank rows over 400 days, from
//! three starts. Needs `FFE_WORLD_CACHE` pointing at a built world cache.
//!
//! `FFE_WORLD_CACHE=<data.bin> cargo test -p ffe-rs --test bulletin_board_rows -- --ignored`

use ffe_rs::flight::{Flight, Mode};
use ffe_rs::navigation::{Kind, Navigator};

#[test]
#[ignore = "Local-only: FFE_WORLD_CACHE"]
fn london_board_has_no_blank_rows() {
    let cache =
        ffe_content::read(&std::fs::read(std::env::var_os("FFE_WORLD_CACHE").unwrap()).unwrap())
            .unwrap();
    let assets = ffe_rs::scripts::Assets::load(&cache).expect("assets");
    let messages =
        ffe_core::message_strings::Messages::new(cache.asset("base:text/messages").unwrap())
            .unwrap();
    let mut blanks = 0;
    for start in [0u8, 1, 4] {
        let mut nav = Navigator::new_game(&cache, start).unwrap();
        let sol = (0..nav.system_count())
            .find(|i| nav.system_name_for(nav.system_code(*i).unwrap()) == Some("Sol"))
            .unwrap();
        nav.jump(&cache, sol).unwrap();
        nav.spawn_system_traffic(&cache, [0; 3], [0.0, 0.0, 1.0], 0);
        let london = nav
            .bodies
            .iter()
            .position(|b| b.kind == Kind::Starport && b.name == "London")
            .unwrap();
        let mut state = Flight {
            mode: Mode::Docked,
            credits: 1_000_000,
            ..Flight::default()
        };
        ffe_rs::scripts::with_all(&mut state, &mut nav, &cache, |scripts, hooks, _| {
            *scripts = Some(ffe_rs::scripts::new_game(&assets, hooks, true).unwrap());
        });
        for day in 0..400u32 {
            nav.advance(&cache, 86_400.0);
            let today = ffe_rs::scripts::absolute_day(nav.clock);
            let native: Vec<_> = nav
                .station_offers(&cache, london)
                .unwrap()
                .posts
                .iter()
                .enumerate()
                .map(|(index, post)| ffe_rs::scripts::native_entry(index, post.code))
                .collect();
            ffe_rs::scripts::with_hooks(&mut state, &mut nav, &cache, |scripts, hooks, _| {
                scripts
                    .daily(&assets.image, &assets.stories, hooks, today, true)
                    .unwrap();
                hooks.native = native;
                scripts.open_screen(&assets.image, hooks, today, 2).unwrap();
            });
            let posts = nav.station_offers(&cache, london).unwrap().posts.clone();
            let menu = state.scripts.as_ref().unwrap().engine.menu.clone();
            let wanted: Vec<_> = menu
                .entries
                .iter()
                .filter(|entry| ffe_rs::scripts::native_index(entry).is_none())
                .copied()
                .collect();
            let scripted = ffe_rs::scripts::expand_all(
                &mut state, &mut nav, &cache, london, &assets, &messages, "Jameson", &wanted,
            );
            let adverts: Vec<String> = posts.iter().map(|p| p.text.clone()).collect();
            let rows = ffe_rs::station::menu_rows(&menu.entries, &adverts, &scripted);
            for (row, text) in rows.iter().enumerate() {
                if text.trim().is_empty() {
                    blanks += 1;
                    eprintln!(
                        "start {start} day {day} row {row}: entry {:?} (posts {} native {} scripted {})",
                        menu.entries[row],
                        posts.len(),
                        menu.entries.len() - wanted.len(),
                        scripted.len()
                    );
                }
            }
        }
    }
    assert_eq!(blanks, 0);
}
