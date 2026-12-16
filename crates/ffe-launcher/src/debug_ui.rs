//! The Debug page, offered only when the launcher is started with `--debug`
//! (`launcher.bat` does): the game's debug console and its commands, then where
//! the next new game begins, in what ship, with what money and equipment. Saved
//! in `launcher.cfg`.

use super::*;
use ffe_rs::debug_console::COMMANDS;
use ffe_rs::debug_start::{self, Catalogue, Category, DebugStart, Port, CATALOGUE_THREAD};

/// The list's columns: their names and widths.
const COLUMNS: [(&str, f32); 5] = [
    ("Name", 300.0),
    ("System", 290.0),
    ("World type", 190.0),
    ("Tech", 80.0),
    ("Population", 120.0),
];
const ROW: f32 = 24.0;

#[derive(Default)]
pub(super) struct DebugPage {
    list: Option<Result<Catalogue, String>>,
    loading: Option<Receiver<Result<Catalogue, String>>>,
    /// The game folder the list was made from.
    from: PathBuf,
    search: String,
    /// The world type shown: 0 is all of them.
    world: usize,
    /// The column sorted by, and whether it runs backwards.
    sort: (usize, bool),
}

impl DebugPage {
    /// Make the list for `game` in the background, once.
    fn load(&mut self, ctx: &egui::Context, game: &Path) {
        if self.from != game {
            self.from = game.to_path_buf();
            self.list = None;
            let (send, receive) = mpsc::channel();
            let game = game.to_path_buf();
            let started = std::thread::Builder::new()
                .name(CATALOGUE_THREAD.to_owned())
                .spawn(move || {
                    let _ = send.send(debug_start::catalogue_of(&game));
                });
            match started {
                Ok(_) => self.loading = Some(receive),
                Err(error) => self.list = Some(Err(error.to_string())),
            }
        }
        if let Some(receive) = &self.loading {
            match receive.try_recv() {
                Ok(list) => {
                    self.list = Some(list);
                    self.loading = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.list = Some(Err("The list could not be made.".to_owned()));
                    self.loading = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
    }
}

/// The ports that match the search and world type, in the chosen order.
fn shown<'a>(
    ports: &'a [Port],
    search: &str,
    world: Option<&str>,
    (column, back): (usize, bool),
) -> Vec<&'a Port> {
    let search = search.to_lowercase();
    let mut shown: Vec<&Port> = ports
        .iter()
        .filter(|port| world.is_none_or(|world| port.biome == world))
        .filter(|port| {
            search.is_empty()
                || [&port.name, &port.system, &port.world]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&search))
        })
        .collect();
    shown.sort_by(|a, b| {
        let order = match column {
            0 => a.name.cmp(&b.name),
            1 => a.system.cmp(&b.system),
            2 => a.biome.cmp(b.biome),
            3 => a.tech.cmp(&b.tech),
            _ => a.population.cmp(&b.population),
        };
        if back {
            order.reverse()
        } else {
            order
        }
    });
    shown
}

/// One line of the list; the first cell is the port's.
fn row(ui: &mut egui::Ui, cells: [&str; 5], selected: bool, colour: Color32) -> egui::Response {
    let width = COLUMNS.iter().map(|(_, width)| width).sum();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    if selected || response.hovered() {
        let fill = if selected { OLIVE } else { PANEL };
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    let mut left = rect.left();
    for (cell, (_, width)) in cells.into_iter().zip(COLUMNS) {
        let column = Rect::from_min_size(pos2(left, rect.top()), vec2(width - 8.0, ROW));
        ui.painter().with_clip_rect(column).text(
            pos2(left + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            cell,
            egui::FontId::proportional(15.0),
            colour,
        );
        left += width;
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A choice of number: off keeps the start's own.
fn amount(ui: &mut egui::Ui, value: &mut Option<i32>, first: i32, most: i32) {
    let mut set = value.is_some();
    if let Some(number) = value.as_mut() {
        ui.add(egui::DragValue::new(number).range(0..=most).speed(1.0));
    }
    if toggle(ui, &mut set) {
        *value = set.then_some(first);
    }
}

/// The equipment fields of the page, as counts of each record.
fn equipment_choice(ui: &mut egui::Ui, items: &mut Vec<u8>) {
    let all: Vec<_> = debug_start::items().collect();
    let mut counts = [0_u8; 256];
    for &item in items.iter() {
        counts[usize::from(item)] = counts[usize::from(item)].saturating_add(1);
    }
    let of = |category: Category| {
        all.iter()
            .filter(move |(_, item)| item.category == category)
    };
    // The lasers keep their order: the front one first.
    let mut lasers = [0, 1].map(|mount| {
        items
            .iter()
            .filter(|&&i| of(Category::Laser).any(|&(index, _)| index == i))
            .nth(mount)
            .copied()
    });
    let mut drive = items
        .iter()
        .copied()
        .find(|&i| of(Category::Drive).any(|&(index, _)| index == i));

    egui::Grid::new("debug-general")
        .num_columns(3)
        .spacing(vec2(28.0, 6.0))
        .show(ui, |ui| {
            for (at, (index, item)) in of(Category::General).enumerate() {
                let count = &mut counts[usize::from(*index)];
                let mut fitted = *count > 0;
                if ui.checkbox(&mut fitted, item.name).changed() {
                    *count = u8::from(fitted);
                }
                if at % 3 == 2 {
                    ui.end_row();
                }
            }
        });
    ui.add_space(8.0);

    for (mount, label) in ["Front laser", "Rear laser"].into_iter().enumerate() {
        let records: Vec<_> = of(Category::Laser).collect();
        let mut names = vec!["None".to_owned()];
        names.extend(records.iter().map(|(_, item)| item.name.to_owned()));
        let mut chosen = lasers[mount]
            .and_then(|laser| records.iter().position(|&&(index, _)| index == laser))
            .map_or(0, |at| at + 1);
        option_row(ui, label, "", |ui| {
            widgets::combo(ui, label, 320.0, &mut chosen, &names);
        });
        lasers[mount] = chosen.checked_sub(1).map(|at| records[at].0);
    }
    let records: Vec<_> = of(Category::Drive).collect();
    let mut names = vec!["The ship's own".to_owned()];
    names.extend(records.iter().map(|(_, item)| item.name.to_owned()));
    let mut chosen = drive
        .and_then(|drive| records.iter().position(|&&(index, _)| index == drive))
        .map_or(0, |at| at + 1);
    option_row(ui, "Hyperdrive", "", |ui| {
        widgets::combo(ui, "debug-drive", 320.0, &mut chosen, &names);
    });
    drive = chosen.checked_sub(1).map(|at| records[at].0);

    egui::Grid::new("debug-counted")
        .num_columns(4)
        .spacing(vec2(28.0, 6.0))
        .show(ui, |ui| {
            let counted = [
                (Category::Shield, 10),
                (Category::Cabin, 50),
                (Category::Missile, 10),
                (Category::Mining, 10),
            ];
            let mut at = 0;
            for (category, most) in counted {
                for (index, item) in of(category) {
                    ui.label(item.name);
                    ui.add(
                        egui::DragValue::new(&mut counts[usize::from(*index)])
                            .range(0..=most)
                            .speed(0.1),
                    );
                    if at % 2 == 1 {
                        ui.end_row();
                    }
                    at += 1;
                }
            }
        });

    let repeated = |category: Category| {
        of(category).flat_map(|&(index, _)| {
            std::iter::repeat_n(index, usize::from(counts[usize::from(index)]))
        })
    };
    let mut chosen: Vec<u8> = repeated(Category::General).collect();
    chosen.extend(lasers.into_iter().flatten());
    chosen.extend(drive);
    for category in [
        Category::Shield,
        Category::Cabin,
        Category::Missile,
        Category::Mining,
    ] {
        chosen.extend(repeated(category));
    }
    // The same equipment in another order is not a change.
    let sorted = |items: &[u8]| {
        let mut items = items.to_vec();
        items.sort_unstable();
        items
    };
    let moved = lasers
        != [0, 1].map(|mount| {
            items
                .iter()
                .filter(|&&i| of(Category::Laser).any(|&(index, _)| index == i))
                .nth(mount)
                .copied()
        });
    if moved || sorted(&chosen) != sorted(items) {
        *items = chosen;
    }
}

impl App {
    pub(super) fn debug_screen(&mut self, ui: &mut egui::Ui, panel: Rect) {
        let inner = widgets::page_panel(ui, panel);
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal(|ui| {
                ui.label(widgets::text("Debug", 30.0, draw::BOLD, CREAM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.defaults_button(ui);
                });
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new("Changes are saved as you make them and apply from the next launch.")
                    .color(DIM),
            );
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("debug-page")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.console_options(ui);
                    self.debug_start_options(ui);
                });
        });
    }

    /// The console's switch and what can be typed in it.
    fn console_options(&mut self, ui: &mut egui::Ui) {
        let before = self.launcher.clone();
        section(ui, "Console");
        option_row(
            ui,
            "Debug console",
            "In the game the ` key (left of 1) opens it. Type a command and press Enter.",
            |ui| {
                toggle(ui, &mut self.launcher.debug_console);
            },
        );
        egui::Grid::new("debug-commands")
            .num_columns(2)
            .spacing(vec2(28.0, 4.0))
            .show(ui, |ui| {
                for (name, what) in COMMANDS {
                    ui.label(widgets::text(*name, 16.0, draw::BOLD, CREAM));
                    ui.label(RichText::new(*what).color(DIM));
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "The names to type are listed in the debug folder beside the game: \
                 equipment.txt, cargo.txt, ship.txt and locations.txt, written when the game \
                 starts. Part of a name is enough when only one matches.",
            )
            .color(DIM),
        );
        if self.launcher != before {
            self.save_launcher();
        }
    }

    fn debug_start_options(&mut self, ui: &mut egui::Ui) {
        let before = self.launcher.clone();
        self.debug_page.load(ui.ctx(), &self.launcher.game);
        let mut debug = DebugStart::parse(&self.launcher.debug_start).unwrap_or_default();
        let saved = debug.clone();

        section(ui, "Debug start");
        option_row(
            ui,
            "Use these options",
            "They change the next new game, only when the launcher is started by launcher.bat. \
             Loading a saved game is not changed.",
            |ui| {
                toggle(ui, &mut self.launcher.debug_on);
            },
        );

        let page = &mut self.debug_page;
        let list = match &page.list {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading the galaxy from the game files...");
                });
                return self.keep_debug(before, saved, debug);
            }
            Some(Err(error)) => {
                ui.label(RichText::new(error).color(FAILED));
                return self.keep_debug(before, saved, debug);
            }
            Some(Ok(list)) => list,
        };

        section(ui, "Start at");
        let current = debug
            .place
            .and_then(|place| list.ports.iter().find(|port| port.place == place));
        ui.horizontal(|ui| {
            ui.label(match current {
                Some(port) => format!(
                    "{} on {}, {} ({})",
                    port.name, port.world, port.system, port.biome
                ),
                None => "The start's own port".to_owned(),
            });
            if debug.place.is_some() && ui.add(pill("Use the start's own", false)).clicked() {
                debug.place = None;
            }
        });
        let mut worlds: Vec<&str> = list.ports.iter().map(|port| port.biome).collect();
        worlds.sort_unstable();
        worlds.dedup();
        let mut names = vec!["All world types".to_owned()];
        names.extend(worlds.iter().map(|world| (*world).to_owned()));
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut page.search)
                    .hint_text("Search name, system or world")
                    .desired_width(320.0),
            );
            widgets::combo(ui, "debug-world", 220.0, &mut page.world, &names);
        });
        let world = page.world.checked_sub(1).and_then(|at| worlds.get(at));
        let ports = shown(&list.ports, &page.search, world.copied(), page.sort);
        ui.label(RichText::new(format!("{} ports and stations", ports.len())).color(DIM));
        if let Some(column) = {
            let width = COLUMNS.iter().map(|(_, width)| width).sum();
            let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
            let mut left = rect.left();
            let mut clicked = None;
            for (column, (name, width)) in COLUMNS.into_iter().enumerate() {
                let cell = Rect::from_min_size(pos2(left, rect.top()), vec2(width, ROW));
                let id = ui.id().with(("debug-column", column));
                if ui.interact(cell, id, Sense::click()).clicked() {
                    clicked = Some(column);
                }
                let arrow = match page.sort {
                    (sorted, false) if sorted == column => " \u{2191}",
                    (sorted, true) if sorted == column => " \u{2193}",
                    _ => "",
                };
                ui.painter().text(
                    pos2(left + 6.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{name}{arrow}"),
                    egui::FontId::proportional(15.0),
                    CYAN,
                );
                left += width;
            }
            clicked
        } {
            page.sort = (column, page.sort.0 == column && !page.sort.1);
        }
        egui::ScrollArea::vertical()
            .id_salt("debug-ports")
            .max_height(ROW * 10.0)
            .auto_shrink([false, false])
            .show_rows(ui, ROW, ports.len(), |ui, rows| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for port in &ports[rows] {
                    let cells = [
                        port.name.as_str(),
                        &port.system,
                        port.biome,
                        &port.tech.to_string(),
                        &port.population.to_string(),
                    ];
                    let selected = debug.place == Some(port.place);
                    if row(ui, cells, selected, CREAM).clicked() {
                        debug.place = Some(port.place);
                    }
                }
            });

        section(ui, "Ship and money");
        let mut ships = vec!["The start's own".to_owned()];
        ships.extend(
            list.ships
                .iter()
                .map(|ship| format!("{} ({} t)", ship.name, ship.cargo)),
        );
        let mut ship = debug
            .ship
            .and_then(|model| list.ships.iter().position(|ship| ship.model == model))
            .map_or(0, |at| at + 1);
        option_row(ui, "Ship", "With the tonnes it can carry.", |ui| {
            widgets::combo(ui, "debug-ship", 320.0, &mut ship, &ships);
        });
        debug.ship = ship.checked_sub(1).map(|at| list.ships[at].model);
        option_row(ui, "Credits", "Off keeps the start's money.", |ui| {
            amount(ui, &mut debug.cash, 100_000, i32::MAX);
        });
        let mut fuel = debug.fuel.map(i32::from);
        option_row(
            ui,
            "Hydrogen fuel (tonnes)",
            "Off keeps the start's.",
            |ui| amount(ui, &mut fuel, 20, 999),
        );
        debug.fuel = fuel.and_then(|fuel| u16::try_from(fuel).ok());

        section(ui, "Equipment");
        let mut choose = debug.items.is_some();
        option_row(
            ui,
            "Choose the equipment",
            "Off keeps what the start is delivered with.",
            |ui| {
                toggle(ui, &mut choose);
            },
        );
        if choose != debug.items.is_some() {
            debug.items = choose.then(|| debug_start::kit_of(self.launcher.start));
        }
        if let Some(items) = debug.items.as_mut() {
            equipment_choice(ui, items);
        }
        self.keep_debug(before, saved, debug);
    }

    /// Save what changed on the Debug page; a new choice turns the options on.
    fn keep_debug(&mut self, before: Launcher, saved: DebugStart, debug: DebugStart) {
        if debug != saved {
            self.launcher.debug_start = debug.to_text();
            self.launcher.debug_on = !debug.is_empty();
        }
        if self.launcher != before {
            self.save_launcher();
        }
    }
}
