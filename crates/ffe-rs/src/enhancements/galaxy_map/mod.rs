//! The enhanced (flat) galaxy map (`enhancement-12`): a 2D top-down starfield
//! that replaces the original's 3D scene, with a Sol indicator and multi-step
//! `X` routes. The projection is pure so the geometry is unit-testable; the
//! screen draws the [`Plot`] list through `Screen::draw_enhanced_galaxy`.
//!
//! Docs: `docs/notes/galaxy-map.md` and `docs/notes/enhancements.md`.

pub mod course;

use crate::galaxy_map::{sector_code, Selected};
use crate::navigation::{RouteCheck, RouteProblem};
use ffe_core::sector::{self, Tables as SectorTables};

/// Pixels per 16.16 unit at the opening zoom: one sector (0x1_0000) is 128
/// pixels, so about two and a half sectors span the 320-pixel view.
pub const DEFAULT_ZOOM: f64 = 1.0 / 512.0;
/// The smallest and largest zoom, in pixels per unit (roughly 8x in and 32x out).
pub const MIN_ZOOM: f64 = 1.0 / 8192.0;
pub const MAX_ZOOM: f64 = 1.0 / 16.0;
/// The centre of the 320x158 view.
pub const VIEW_CX: f64 = 160.0;
pub const VIEW_CY: f64 = 79.0;
pub const VIEW_W: i32 = 320;
pub const VIEW_H: i32 = 158;
/// Sol's sector, the origin the map's corner "Sector: x,y" text is relative to.
pub const SOL_SECTOR: [i32; 2] = [0x1718, 0x1524];
/// The Sol star itself (star 0 of its sector, F856's 16.16 position): half a sector
/// in from the sector's corner, not on it.
pub const SOL_POSITION: [i32; 3] = [0x1718_8000, 0x1524_a000, 0xffff_9400u32 as i32];

/// One star of the flat map, projected into logical view coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plot {
    /// The system code (sector + star number), for selection and jumps.
    pub code: u32,
    /// The star's 16.16 position (F856).
    pub position: [i32; 3],
    pub x: i32,
    pub y: i32,
    /// Dot radius in pixels; a depth cue from the star's z (lower = smaller).
    pub size: i32,
    pub kind: u16,
}

/// One line of the map's grid, in view pixels (see [`EnhancedMap::grid_lines`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridLine {
    /// A vertical line (at an x) rather than a horizontal one (at a y).
    pub vertical: bool,
    pub at: i32,
    /// A strong line (a sector edge or a multiple of it) rather than a faint one.
    pub major: bool,
}

/// One step of the multi-step route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waypoint {
    pub code: u32,
    pub position: [i32; 3],
    /// A stop the course plotter put in to reach the star clicked after it, rather than a
    /// star the player clicked.
    pub auto: bool,
}

/// The enhanced map's state: the pan centre, zoom, the selection and the route.
#[derive(Debug, Clone)]
pub struct EnhancedMap {
    /// The view centre in 16.16 sectors (`+0x23a`/`+0x23e` of the original).
    pub centre: [i32; 2],
    pub zoom: f64,
    /// The player's current system (16.16), for recentre and route legs.
    pub home: [i32; 3],
    /// Its system code (`u32::MAX` until the game says), for plotting a course from it.
    pub home_code: u32,
    /// The stars of the sectors already generated: (code, 16.16 position, type word).
    #[allow(clippy::type_complexity)]
    stars: std::cell::RefCell<std::collections::HashMap<(u16, u16), Vec<(u32, [i32; 3], u16)>>>,
    /// The drive's range in its units (`DATA_008907`).
    pub reach: i32,
    pub selected: Option<Selected>,
    /// The `X` route, in the order it was marked.
    pub route: Vec<Waypoint>,
    /// The last course plotted, so pointing at a far star plots it once rather than every
    /// frame, and the click after it reuses it.
    course: std::cell::RefCell<Option<CourseMemo>>,
    /// The projected dot list for one centre and zoom. At heavy zoom-out the
    /// list walks dozens of sectors, so a still view reuses it.
    plot_cache: std::cell::RefCell<Option<CachedPlots>>,
    /// The star the pointer has rested on and since when: the hover panel's text scrolls
    /// on this clock, which restarts whenever the pointer moves to another star.
    hover_since: Option<(u32, std::time::Instant)>,
    /// The last inspected system's docking facilities, generated once per hover target.
    hover_ports: Option<(u32, Option<PortCounts>)>,
}

/// A projected dot list and the view it belongs to.
#[derive(Debug, Clone)]
struct CachedPlots {
    centre: [i32; 2],
    zoom: u64,
    /// The sorted codes always kept, so a new route stop or selection rebuilds.
    keep: Vec<u32>,
    plots: Vec<Plot>,
}

/// A plotted course and what it was plotted for.
#[derive(Debug, Clone)]
struct CourseMemo {
    from: u32,
    to: u32,
    reach: i32,
    result: Result<Vec<course::Stop>, course::CourseError>,
}

/// The most star dots the map keeps after merging. Beyond this the extra dots
/// only add overdraw: at the farthest zoom-out the view spans dozens of sectors
/// and thousands of stars land on the same few pixels.
const MAX_DOTS: usize = 700;

/// The dot cell for a zoom: every star at ordinary zoom, coarser squares as
/// more of the galaxy comes into view.
fn dot_cell(zoom: f64) -> i32 {
    if zoom <= MIN_ZOOM * 2.0 {
        8
    } else if zoom <= DEFAULT_ZOOM / 2.0 {
        4
    } else if zoom < DEFAULT_ZOOM {
        2
    } else {
        1
    }
}

/// Keep the largest dot of each `cell` x `cell` square (the depth cue is the
/// only thing that distinguishes stars that land on the same pixel).
fn merge_plots(plots: &[Plot], cell: i32) -> Vec<Plot> {
    if cell <= 1 {
        return plots.to_vec();
    }
    let mut cells: std::collections::HashMap<(i32, i32), usize> = std::collections::HashMap::new();
    let mut out: Vec<Plot> = Vec::with_capacity(plots.len());
    for &plot in plots {
        let key = (plot.x.div_euclid(cell), plot.y.div_euclid(cell));
        match cells.get(&key) {
            Some(&at) => {
                if plot.size > out[at].size {
                    out[at] = plot;
                }
            }
            None => {
                cells.insert(key, out.len());
                out.push(plot);
            }
        }
    }
    out
}

/// Merge to the base cell, then widen it until the budget holds: a dense
/// galaxy is drawn as a density map rather than one dot per star. The codes in
/// `keep` (route stops and the selection) always keep a dot of their own, so
/// they stay pickable even when a brighter neighbour shares their cell.
fn merged_plots(plots: &[Plot], zoom: f64, keep: &std::collections::HashSet<u32>) -> Vec<Plot> {
    let mut cell = dot_cell(zoom);
    let mut out = merge_plots(plots, cell);
    while out.len() > MAX_DOTS && cell < 24 {
        cell += 2;
        out = merge_plots(plots, cell);
    }
    for &plot in plots {
        if keep.contains(&plot.code) && !out.iter().any(|kept| kept.code == plot.code) {
            out.push(plot);
        }
    }
    out
}

impl EnhancedMap {
    pub fn new(home: [i32; 3], reach: i32) -> Self {
        Self {
            centre: [home[0], home[1]],
            zoom: DEFAULT_ZOOM,
            home,
            home_code: u32::MAX,
            stars: std::cell::RefCell::default(),
            reach,
            selected: None,
            route: Vec::new(),
            course: std::cell::RefCell::default(),
            plot_cache: std::cell::RefCell::default(),
            hover_since: None,
            hover_ports: None,
        }
    }

    /// The most efficient course from where the route has got to to `star` (see
    /// [`course::plot_in_galaxy`]), remembered for the next call with the same ends.
    pub fn course_to(
        &self,
        star: course::Stop,
        plan: &PlanContext<'_>,
    ) -> Result<Vec<course::Stop>, course::CourseError> {
        let (from_code, from_position) = self.route_end();
        if let Some(memo) = self.course.borrow().as_ref() {
            if (memo.from, memo.to, memo.reach) == (from_code, star.code, self.reach) {
                return memo.result.clone();
            }
        }
        let from = course::Stop {
            code: from_code,
            position: from_position,
        };
        let result = course::plot_in_galaxy(
            plan.sectors,
            plan.systems,
            from,
            star,
            self.reach,
            plan.fuel,
        );
        *self.course.borrow_mut() = Some(CourseMemo {
            from: from_code,
            to: star.code,
            reach: self.reach,
            result: result.clone(),
        });
        result
    }

    /// `Home`/`C`: back to the player's system, level, at the opening zoom.
    pub fn recentre(&mut self) {
        self.centre = [self.home[0], self.home[1]];
        self.zoom = DEFAULT_ZOOM;
    }

    /// Move the centre by `x`/`y` (16.16 sectors): the right-drag pan.
    pub fn pan(&mut self, x: i32, y: i32) {
        self.centre = [
            self.centre[0].wrapping_add(x),
            self.centre[1].wrapping_add(y),
        ];
    }

    /// Move the view by `right`/`up` screen pixels (the arrow keys): the stars
    /// slide the other way, so Right looks further right.
    pub fn pan_pixels(&mut self, right: f64, up: f64) {
        self.pan(
            (right / self.zoom).round() as i32,
            (up / self.zoom).round() as i32,
        );
    }

    /// Select `star` (a click on it). Only a click selects: panning the view, with
    /// the keys or the mouse, never does, and the selection holds until another
    /// star is clicked.
    pub fn pick(&mut self, code: u32, position: [i32; 3], kind: u16) {
        self.selected = Some(Selected {
            position,
            code,
            kind,
        });
    }

    /// The star with system `code` (sector x in bits 0..12, y in 13..25, its number in
    /// the sector in 26..31), for the pages of a star that is not on view.
    pub fn star(&self, tables: &SectorTables, code: u32) -> Option<Selected> {
        let (x, y) = ((code & 0x1fff) as u16, ((code >> 13) & 0x1fff) as u16);
        let stars = tables.stars(x, y);
        let star = stars.get((code >> 26) as usize)?;
        Some(Selected {
            position: sector::position(x, y, &star.vector),
            code,
            kind: star.kind,
        })
    }

    /// Scale the zoom by `factor` (over 1 zooms in).
    pub fn zoom_by(&mut self, factor: f64) {
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    }

    /// Project a 16.16 position into view coordinates: the galaxy's x runs right
    /// and y runs up (screen y is inverted), and the star's z sizes its dot.
    pub fn project(&self, position: [i32; 3]) -> (i32, i32, i32) {
        let x = (VIEW_CX + (position[0] - self.centre[0]) as f64 * self.zoom).round() as i32;
        let y = (VIEW_CY - (position[1] - self.centre[1]) as f64 * self.zoom).round() as i32;
        let t = ((position[2] + 0x1_0000) as f64 / 0x2_0000 as f64).clamp(0.0, 1.0);
        let size = (1.0 + t * 2.0).round() as i32;
        (x, y, size)
    }

    /// Every star on the view, projected: those of every sector the view covers (the stars
    /// of a sector are generated once and kept).
    pub fn plots(&self, tables: &SectorTables) -> Vec<Plot> {
        let keep: std::collections::HashSet<u32> = self
            .route
            .iter()
            .map(|waypoint| waypoint.code)
            .chain(self.selected.iter().map(|selected| selected.code))
            .collect();
        let mut keep_key: Vec<u32> = keep.iter().copied().collect();
        keep_key.sort_unstable();
        if let Some(cached) = self.plot_cache.borrow().as_ref() {
            if cached.centre == self.centre
                && cached.zoom == self.zoom.to_bits()
                && cached.keep == keep_key
            {
                return cached.plots.clone();
            }
        }
        let half_width = (VIEW_CX / self.zoom) as i32 + 0x1_0000;
        let half_height = (VIEW_CY / self.zoom) as i32 + 0x1_0000;
        let sectors = |centre: i32, half: i32| {
            let low = centre.wrapping_sub(half) >> 16;
            let high = centre.wrapping_add(half) >> 16;
            // The view never covers more than the zoom limits allow; keep a bad value from
            // looping for ever.
            low..=high.min(low + 80)
        };
        let mut cache = self.stars.borrow_mut();
        let mut out = Vec::new();
        for x in sectors(self.centre[0], half_width) {
            for y in sectors(self.centre[1], half_height) {
                let key = (x as u16, y as u16);
                let stars = cache.entry(key).or_insert_with(|| {
                    tables
                        .stars(key.0, key.1)
                        .iter()
                        .enumerate()
                        .map(|(index, star)| {
                            (
                                sector_code(key.0, key.1) | (index as u32) << 26,
                                sector::position(key.0, key.1, &star.vector),
                                star.kind,
                            )
                        })
                        .collect()
                });
                for (code, position, kind) in stars.iter() {
                    let (px, py, size) = self.project(*position);
                    if (0..VIEW_W).contains(&px) && (0..VIEW_H).contains(&py) {
                        out.push(Plot {
                            code: *code,
                            position: *position,
                            x: px,
                            y: py,
                            size,
                            kind: *kind,
                        });
                    }
                }
            }
        }
        let out = merged_plots(&out, self.zoom, &keep);
        *self.plot_cache.borrow_mut() = Some(CachedPlots {
            centre: self.centre,
            zoom: self.zoom.to_bits(),
            keep: keep_key,
            plots: out.clone(),
        });
        out
    }

    /// Sol's projected position (possibly off-screen) and its distance from the
    /// view's centre, in the drive's units, as the "You" pointer measures its own.
    /// The screen draws an edge arrow, with that distance, when it is off view.
    pub fn sol(&self) -> (i32, i32, i32) {
        let (x, y, _) = self.project(SOL_POSITION);
        let centre = [self.centre[0], self.centre[1], SOL_POSITION[2]];
        (x, y, sector::distance(centre, SOL_POSITION))
    }

    /// The drive's range as a screen radius (the reach circle about the player's
    /// system), derived from the distance of one sector.
    pub fn range_radius(&self) -> i32 {
        let sector_distance = sector::distance([0, 0, 0], [0x1_0000, 0, 0]);
        (self.reach as f64 / sector_distance as f64 * 0x1_0000 as f64 * self.zoom).round() as i32
    }

    /// The map's grid, as lines across the view: one per sector edge, or per 2, 4, 8...
    /// sectors when zoomed out so they never crowd, each a strong line, with fainter
    /// ones between them when there is room (zoomed in). Like Elite Dangerous' galaxy
    /// map, the grid sits under the stars and moves and scales with them.
    pub fn grid_lines(&self) -> Vec<GridLine> {
        const SECTOR: f64 = 65_536.0;
        // The strong lines stay between this many and twice this many pixels apart.
        const MIN_GAP: f64 = 40.0;
        // Fainter lines come in only when they would be at least this far apart.
        const MIN_FAINT_GAP: f64 = 10.0;
        let mut step = 1.0;
        while SECTOR * step * self.zoom < MIN_GAP {
            step *= 2.0;
        }
        while SECTOR * step * 0.5 * self.zoom >= MIN_GAP {
            step *= 0.5;
        }
        let parts = if SECTOR * step * self.zoom / 4.0 >= MIN_FAINT_GAP {
            4
        } else {
            1
        };
        let unit = SECTOR * step / f64::from(parts);
        let mut lines = Vec::new();
        for (vertical, centre, size, mid) in [
            (true, self.centre[0], f64::from(VIEW_W), VIEW_CX),
            (false, self.centre[1], f64::from(VIEW_H), VIEW_CY),
        ] {
            let half = size / 2.0 / self.zoom;
            let first = ((f64::from(centre) - half - unit) / unit).floor() as i64;
            let last = ((f64::from(centre) + half + unit) / unit).ceil() as i64;
            for index in first..=last {
                let world = index as f64 * unit;
                let offset = (world - f64::from(centre)) * self.zoom;
                let at = if vertical { mid + offset } else { mid - offset };
                if (-1.0..=size).contains(&at) {
                    lines.push(GridLine {
                        vertical,
                        at: at.round() as i32,
                        major: index.rem_euclid(i64::from(parts)) == 0,
                    });
                }
            }
        }
        lines
    }

    /// The corner "Sector: x,y" line, relative to Sol (the same as the 3D map's).
    pub fn sector_text(&self) -> String {
        let x = (self.centre[0] >> 16) - SOL_SECTOR[0];
        let y = (self.centre[1] >> 16) - SOL_SECTOR[1];
        format!("Sector: {x},{y}")
    }

    /// The distance of each route leg from the previous point, the player's
    /// system for the first leg.
    pub fn legs(&self) -> Vec<i32> {
        let mut prev = self.home;
        self.route
            .iter()
            .map(|waypoint| {
                let distance = sector::distance(prev, waypoint.position);
                prev = waypoint.position;
                distance
            })
            .collect()
    }

    /// Add a waypoint; a star already at the end of the route is not re-added.
    pub fn add_waypoint(&mut self, code: u32, position: [i32; 3]) {
        if self.route.last().is_none_or(|last| last.code != code) {
            self.route.push(Waypoint {
                code,
                position,
                auto: false,
            });
        }
    }

    /// Remove the waypoint with `code` — and every waypoint after it — so a
    /// `X` press on a mid-route star shortens the route from there. Returns how
    /// many waypoints were removed (0 when the code is not in the route).
    pub fn remove_waypoint_from(&mut self, code: u32) -> usize {
        match self.route.iter().position(|waypoint| waypoint.code == code) {
            Some(index) => {
                let removed = self.route.len() - index;
                self.route.truncate(index);
                removed
            }
            None => 0,
        }
    }

    pub fn clear_route(&mut self) {
        self.route.clear();
    }

    /// The stops of the route that go together with the one at `index`: the star the
    /// player clicked and the stops the plotter put in on the way to it.
    fn group(&self, index: usize) -> std::ops::Range<usize> {
        let mut start = index;
        while start > 0 && self.route[start - 1].auto {
            start -= 1;
        }
        let mut end = index;
        while self.route[end].auto && end + 1 < self.route.len() {
            end += 1;
        }
        // A plotted star the player clicked after the stops it needed is the group's last.
        start..end + 1
    }

    /// Pan and zoom so the player's system and every stop of the route are in view, in the
    /// part of the view the legend and the notes leave clear. The selection is not moved.
    pub fn fit_route(&mut self) {
        if self.route.is_empty() {
            return;
        }
        let points = std::iter::once(self.home).chain(self.route.iter().map(|w| w.position));
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for point in points {
            min_x = min_x.min(point[0]);
            max_x = max_x.max(point[0]);
            min_y = min_y.min(point[1]);
            max_y = max_y.max(point[1]);
        }
        let (width, height) = (
            f64::from(max_x.wrapping_sub(min_x)).max(1.0),
            f64::from(max_y.wrapping_sub(min_y)).max(1.0),
        );
        // The clear area: x 20..300, y 34..108.
        let zoom = (280.0 / width).min(74.0 / height);
        self.zoom = zoom.clamp(MIN_ZOOM, DEFAULT_ZOOM);
        // The clear area's middle is a little above the view's, so the centre sits below the
        // route's by that much.
        self.centre = [
            min_x.wrapping_add(max_x.wrapping_sub(min_x) / 2),
            min_y
                .wrapping_add(max_y.wrapping_sub(min_y) / 2)
                .wrapping_sub((8.0 / self.zoom) as i32),
        ];
    }

    /// Take the star `code` off the route, with the stops that were plotted to reach it
    /// (the other stars of the route are untouched). Returns how many stops went.
    pub fn remove_star(&mut self, code: u32) -> usize {
        let Some(index) = self.route.iter().position(|waypoint| waypoint.code == code) else {
            return 0;
        };
        let group = self.group(index);
        let removed = group.len();
        self.route.drain(group);
        removed
    }

    /// Where the route has got to: its last stop, or the player's system.
    pub fn route_end(&self) -> (u32, [i32; 3]) {
        self.route
            .last()
            .map_or((self.home_code, self.home), |last| {
                (last.code, last.position)
            })
    }

    /// A click on a star: add it to the route, or take it off again when it is
    /// already on it. The player's own system is not a destination.
    pub fn toggle_waypoint(&mut self, code: u32, position: [i32; 3]) -> Toggled {
        if sector::distance(self.home, position) == 0 {
            return Toggled::Ignored;
        }
        if self.remove_star(code) > 0 {
            Toggled::Removed
        } else {
            self.route.push(Waypoint {
                code,
                position,
                auto: false,
            });
            Toggled::Added
        }
    }

    /// A click on a star, with a course plotted when it is beyond one jump of where the
    /// route has got to: a star in range is added as it is; a star farther away is
    /// reached by the stops [`course::plot_in_galaxy`] finds, which are marked `auto`
    /// so a second click on the star takes them all off again.
    pub fn click_star(&mut self, star: course::Stop, plan: &PlanContext<'_>) -> Clicked {
        if sector::distance(self.home, star.position) == 0 {
            return Clicked::Ignored;
        }
        let removed = self.remove_star(star.code);
        if removed > 0 {
            return Clicked::Removed(removed);
        }
        let from_position = self.route_end().1;
        if self.reach <= 0 || sector::distance(from_position, star.position) <= self.reach {
            self.route.push(Waypoint {
                code: star.code,
                position: star.position,
                auto: false,
            });
            return Clicked::Added;
        }
        match self.course_to(star, plan) {
            Ok(stops) => {
                let last = stops.len() - 1;
                for (index, stop) in stops.iter().enumerate() {
                    self.route.push(Waypoint {
                        code: stop.code,
                        position: stop.position,
                        auto: index != last,
                    });
                }
                Clicked::Plotted(stops)
            }
            Err(error) => Clicked::NoCourse(error),
        }
    }

    /// The line from the middle of the view to the player's own system: it ends
    /// at the system when that is on view and at the view's edge when it is not,
    /// so there is always a way back.
    pub fn home_pointer(&self) -> Pointer {
        let (x, y, _) = self.project(self.home);
        let on_view = (0..VIEW_W).contains(&x) && (0..VIEW_H).contains(&y);
        let tip = if on_view { (x, y) } else { edge_point((x, y)) };
        let centre = [self.centre[0], self.centre[1], self.home[2]];
        Pointer {
            tip,
            on_view,
            distance: sector::distance(self.home, centre),
        }
    }
}

/// Why a course cannot be flown, in a line: a fuel shortage says what the whole course
/// needs against the hold (`total` tonnes, `have` in the hold), not just the leg it ran
/// out at; a range problem names the leg and both distances.
pub fn course_problem(problem: &RouteProblem, total: i32, have: i32) -> String {
    match problem {
        RouteProblem::Fuel { .. } => {
            format!("Cannot fly this course yet: it needs {total} t of fuel, the hold has {have} t")
        }
        other => format!("Cannot fly this course: {other}"),
    }
}

/// What the map needs to plot a course.
pub struct PlanContext<'a> {
    pub sectors: &'a SectorTables<'a>,
    pub systems: Option<&'a ffe_core::galaxy::Tables<'a>>,
    /// The tonnes of fuel the drive burns on a jump of a distance (F899), whatever the
    /// hold carries; `None` counts a tonne a jump.
    pub fuel: &'a dyn Fn(i32) -> Option<i32>,
}

/// What [`EnhancedMap::click_star`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clicked {
    /// The star was one jump on and went into the route as it is.
    Added,
    /// The star (and the stops plotted to reach it) came off the route; how many stops.
    Removed(usize),
    /// A course was plotted through these stops, the star last.
    Plotted(Vec<course::Stop>),
    NoCourse(course::CourseError),
    /// The player's own system.
    Ignored,
}

impl Clicked {
    /// The line the console says for the click on the star called `name`.
    pub fn message(
        &self,
        name: &str,
        route_len: usize,
        name_of: &dyn Fn(u32) -> Option<String>,
    ) -> String {
        match self {
            Self::Added => format!(
                "{name} added: route of {route_len} jump(s). Click it again to remove it; H flies the route."
            ),
            Self::Removed(1) => format!("{name} removed: route of {route_len} jump(s)."),
            Self::Removed(stops) => format!(
                "{name} and the {} stop(s) plotted to it removed: route of {route_len} jump(s).",
                stops - 1
            ),
            Self::Plotted(stops) => {
                let via: Vec<String> = stops[..stops.len() - 1]
                    .iter()
                    .map(|stop| name_of(stop.code).unwrap_or_else(|| "?".to_owned()))
                    .collect();
                format!(
                    "Course to {name}: {} jumps via {}. H flies it; click {name} again to clear it.",
                    stops.len(),
                    via.join(", ")
                )
            }
            Self::NoCourse(error) => format!("{name}: {error}"),
            Self::Ignored => format!("{name} is the system you are in."),
        }
    }
}

/// What a click on a star did to the route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggled {
    Added,
    Removed,
    /// The star is the player's own system.
    Ignored,
}

/// `enhancement-17`: an active contract's destination on the map, ringed in amber where it
/// is on view and pointed at from the edge where it is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionMark {
    /// The star, or where the line to it leaves the view.
    pub point: (i32, i32),
    pub on_view: bool,
    pub label: String,
}

/// The mission marks' colour (the amber of the map's warnings).
pub const MISSION_COLOUR: u8 = 0x5f;

/// The marks for `missions` (each destination's 16.16 position and its label).
pub fn mission_marks(map: &EnhancedMap, missions: &[([i32; 3], String)]) -> Vec<MissionMark> {
    missions
        .iter()
        .map(|(position, label)| {
            let (x, y, _) = map.project(*position);
            let on_view = (0..VIEW_W).contains(&x) && (0..VIEW_H).contains(&y);
            MissionMark {
                point: if on_view { (x, y) } else { edge_point((x, y)) },
                on_view,
                label: label.clone(),
            }
        })
        .collect()
}

/// A pointer from the middle of the view toward a point, ending on the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pointer {
    /// Where the line ends: the point itself when it is on view.
    pub tip: (i32, i32),
    pub on_view: bool,
    /// The distance from the map's centre to the point, in the drive's units.
    pub distance: i32,
}

/// F828's fuel line from the hyperdrive's report for a jump: `Fuel Required: n t`,
/// `Insufficient Fuel (n t required)` or `Out of Range`.
pub fn fuel_line(report: &ffe_core::hyperspace::Report) -> String {
    if report.result < 0 {
        if report.fuel_needed < 0 {
            "Out of Range".to_owned()
        } else {
            format!("Insufficient Fuel ({}t required)", report.fuel_needed)
        }
    } else {
        format!("Fuel Required: {}t", report.fuel_needed)
    }
}

/// The rectangle a pointer to an off-view point stops at: inside the view, below
/// the legend and controls line along the top and above the notes at the bottom
/// left, so a pointer's label never lands on other text.
pub const EDGE_LEFT: f64 = 14.0;
pub const EDGE_RIGHT: f64 = 306.0;
pub const EDGE_TOP: f64 = 30.0;
pub const EDGE_BOTTOM: f64 = 112.0;

/// Where the ray from the view's centre to `point` leaves [`EDGE_LEFT`]..[`EDGE_BOTTOM`].
pub fn edge_point(point: (i32, i32)) -> (i32, i32) {
    let (dx, dy) = (f64::from(point.0) - VIEW_CX, f64::from(point.1) - VIEW_CY);
    if dx == 0.0 && dy == 0.0 {
        return (VIEW_CX as i32, VIEW_CY as i32);
    }
    let tx = if dx > 0.0 {
        (EDGE_RIGHT - VIEW_CX) / dx
    } else if dx < 0.0 {
        (EDGE_LEFT - VIEW_CX) / dx
    } else {
        f64::INFINITY
    };
    let ty = if dy > 0.0 {
        (EDGE_BOTTOM - VIEW_CY) / dy
    } else if dy < 0.0 {
        (EDGE_TOP - VIEW_CY) / dy
    } else {
        f64::INFINITY
    };
    let scale = tx.min(ty);
    (
        (VIEW_CX + dx * scale).round() as i32,
        (VIEW_CY + dy * scale).round() as i32,
    )
}

/// The plotted star under (`x`, `y`): the nearest within a few pixels of its
/// dot, so a click does not need to be exact.
pub fn hit(plots: &[Plot], x: i32, y: i32) -> Option<&Plot> {
    plots
        .iter()
        .filter(|plot| {
            (plot.x - x).abs() <= HIT + plot.size && (plot.y - y).abs() <= HIT + plot.size
        })
        .min_by_key(|plot| (plot.x - x).pow(2) + (plot.y - y).pow(2))
}

/// How far from a dot's centre a click still counts as on it, in pixels.
pub const HIT: i32 = 5;

/// The classic FFE low-palette colours the map's inhabited systems use, by
/// allegiance (`Market.allegiance >> 6`): red for the Empire, blue for the
/// Federation, green for the Alliance and amber for the independents.
pub const EMPIRE: u8 = 0x10;
pub const FEDERATION: u8 = 0x43;
pub const ALLIANCE: u8 = 0x11;
pub const INDEPENDENT: u8 = 0x5f;
/// Uninhabited systems (population zero) are drawn in plain white.
pub const UNINHABITED: u8 = 15;
/// The reach circle, the route and the line home, in the low palette.
pub const REACH_COLOUR: u8 = 10;
pub const ROUTE_COLOUR: u8 = 13;
pub const HOME_COLOUR: u8 = 0x75;

/// How dangerous a system is to arrive in.
///
/// The measure is the system record's patrol byte (`+6`, `Details::bytes[1]`),
/// the very value F688 draws a new arrival's pirate groups from
/// (`RND(patrol * 4)` groups, each a lone raider or a gang), so a "Safe" system is
/// one where no pirate group is ever drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Threat {
    Safe,
    Low,
    Moderate,
    High,
}

/// The threat colours (the low palette): green, yellow, orange and red.
pub const THREAT_SAFE: u8 = 0x11;
pub const THREAT_LOW: u8 = 18;
pub const THREAT_MODERATE: u8 = 0x58;
pub const THREAT_HIGH: u8 = 0x10;

impl Threat {
    /// The rating of a patrol byte: none, 1-2, 3-4, 5 and over.
    pub fn from_patrol(patrol: u32) -> Self {
        match patrol {
            0 => Self::Safe,
            1..=2 => Self::Low,
            3..=4 => Self::Moderate,
            _ => Self::High,
        }
    }

    /// 0 (safe) to 3 (high), for ordering courses.
    pub fn rank(self) -> u32 {
        match self {
            Self::Safe => 0,
            Self::Low => 1,
            Self::Moderate => 2,
            Self::High => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Safe => "Safe",
            Self::Low => "Low",
            Self::Moderate => "Moderate",
            Self::High => "High",
        }
    }

    pub fn colour(self) -> u8 {
        match self {
            Self::Safe => THREAT_SAFE,
            Self::Low => THREAT_LOW,
            Self::Moderate => THREAT_MODERATE,
            Self::High => THREAT_HIGH,
        }
    }
}

/// A system's danger, or `None` for an uninhabited one (no traffic, no pirates:
/// nothing to rate).
pub fn system_threat(code: u32, tables: &ffe_core::galaxy::Tables) -> Option<Threat> {
    if tables.market(code).population == 0 {
        return None;
    }
    Some(Threat::from_patrol(tables.details(code).bytes[1]))
}

/// The dot colour and inhabited flag for a system, from its F870 market record:
/// the allegiance (`word >> 6`) picks the faction colour, and a zero population
/// is uninhabited. This is the map's faction/inhabited legend data.
pub fn system_marker(code: u32, tables: &ffe_core::galaxy::Tables) -> (u8, bool) {
    let market = tables.market(code);
    if market.population == 0 {
        return (UNINHABITED, false);
    }
    let colour = match market.allegiance >> 6 {
        1 => EMPIRE,
        2 => FEDERATION,
        3 => ALLIANCE,
        _ => INDEPENDENT,
    };
    (colour, true)
}

/// The navigator's route check, as the scene is given it.
pub type RouteChecker<'a> = dyn Fn(&[(u32, [i32; 3])]) -> Result<RouteCheck, RouteProblem> + 'a;

/// What [`scene`] needs from the game besides the map itself.
pub struct SceneContext<'a> {
    pub sectors: &'a SectorTables<'a>,
    pub systems: Option<&'a ffe_core::galaxy::Tables<'a>>,
    /// Local system data for the Modern planner's docking readout.
    pub port_cache: Option<&'a ffe_content::VerifiedCache>,
    /// A system's name by its code.
    pub name_of: &'a dyn Fn(u32) -> Option<String>,
    /// A raw system string by its F830 selector (the description's source).
    pub string_of: &'a dyn Fn(u32) -> Option<Vec<u8>>,
    /// The hyperdrive's report for a distance (`Navigator::report_for`).
    pub report_for: &'a dyn Fn(i32) -> Option<ffe_core::hyperspace::Report>,
    /// The navigator's check of a route from the player's system
    /// (`Navigator::check_route`): the one place the range and the fuel are judged.
    pub check_route: &'a RouteChecker<'a>,
    /// Tonnes of fuel in the hold.
    pub drive_fuel: i32,
    /// The tonnes a jump of a distance burns, whatever the hold carries (see
    /// [`PlanContext::fuel`]).
    pub leg_fuel: &'a dyn Fn(i32) -> Option<i32>,
    /// A commodity's name by its market index (the hover's imports and exports).
    pub commodity_name: &'a dyn Fn(usize) -> Option<String>,
    pub date: String,
    /// The mouse, in view coordinates, when it is over the screen.
    pub mouse: Option<(i32, i32)>,
}

/// The controls along the top of the view (the screen fits them onto lines).
pub const HINT: [&str; 4] = [
    "Click: Add / Remove from route",
    "Arrows / Right Click Drag: Pan",
    "Hover: Info",
    "I: System map",
];

/// The hover line's colours for a populated and an unpopulated system.
pub const POPULATED: u8 = 0x11;
pub const UNPOPULATED: u8 = 0x10;

#[derive(Debug, Clone, Copy)]
struct PortCounts {
    orbital: u8,
    surface: u8,
}

impl PortCounts {
    fn generate(cache: &ffe_content::VerifiedCache, plot: Plot) -> Option<Self> {
        let entry =
            crate::navigation::map_entry(cache, plot.code, plot.position, plot.kind).ok()?;
        let tables =
            ffe_core::galaxy::Tables::new(cache.asset("base:world/system-tables")?).ok()?;
        let mut generator = ffe_core::sysgen::Generator::new(tables);
        generator.generate(&entry.params).ok()?;
        Some(Self {
            orbital: generator.stations,
            surface: generator.starports - generator.stations,
        })
    }

    fn readout(self) -> String {
        if self.orbital == 0 && self.surface == 0 {
            "No docking ports".to_owned()
        } else {
            format!(
                "Docking  {} orbital / {} surface",
                self.orbital, self.surface
            )
        }
    }
}

/// Build everything the screen draws of the enhanced map for this frame.
pub fn scene(map: &mut EnhancedMap, ctx: &SceneContext<'_>) -> crate::screen::EnhancedGalaxy {
    let plots = map.plots(ctx.sectors);
    let selected_plot = map.selected.as_ref().and_then(|selected| {
        plots
            .iter()
            .find(|plot| plot.code == selected.code)
            .copied()
    });
    let hovered_plot = ctx.mouse.and_then(|(x, y)| hit(&plots, x, y)).copied();
    let mut dots = Vec::with_capacity(plots.len());
    let mut labels = Vec::new();
    for plot in &plots {
        let (colour, inhabited) = ctx
            .systems
            .map_or((15u8, false), |tables| system_marker(plot.code, tables));
        dots.push((plot.x, plot.y, plot.size, colour));
        // The stops of the route are numbered in the order they are flown.
        let stop = map.route.iter().position(|w| w.code == plot.code);
        if (inhabited && map.zoom >= DEFAULT_ZOOM / 2.0)
            || stop.is_some()
            || selected_plot.is_some_and(|s| s.code == plot.code)
            || hovered_plot.is_some_and(|h| h.code == plot.code)
        {
            if let Some(name) = (ctx.name_of)(plot.code) {
                labels.push((
                    plot.x,
                    plot.y,
                    stop.map_or(name.clone(), |index| format!("{} {name}", index + 1)),
                ));
            }
        }
    }
    let project_point = |position: [i32; 3]| {
        let (x, y, _) = map.project(position);
        (x, y)
    };
    let home = project_point(map.home);
    let mut route = vec![home];
    route.extend(
        map.route
            .iter()
            .map(|waypoint| project_point(waypoint.position)),
    );
    // Each leg: can the range and the fuel left fly it? Waypoints that leave the
    // player stranded (uninhabited, too little fuel for the next leg) get a warning.
    let legs = map.legs();
    let pairs: Vec<(u32, [i32; 3])> = map
        .route
        .iter()
        .map(|waypoint| (waypoint.code, waypoint.position))
        .collect();
    let check = (ctx.check_route)(&pairs);
    // Legs before the one that cannot be flown are fine; it and the rest are red.
    let leg_ok: Vec<bool> = (0..legs.len())
        .map(|index| match &check {
            Ok(_) => true,
            Err(problem) => problem.leg().is_none_or(|leg| index + 1 < leg),
        })
        .collect();
    let mut warnings = Vec::new();
    if let Ok(flown) = &check {
        // Waypoints that would strand the player: uninhabited, with too little fuel left
        // for the next leg.
        let mut used = 0;
        for (index, distance) in legs.iter().enumerate() {
            used += (ctx.report_for)(*distance).map_or(0, |r| r.fuel_needed.max(0));
            let next = legs.get(index + 1).map_or(1, |d| {
                (ctx.report_for)(*d).map_or(0, |r| r.fuel_needed.max(0))
            });
            let inhabited = ctx
                .systems
                .is_some_and(|tables| tables.market(map.route[index].code).population != 0);
            if !inhabited && flown.have - used < next {
                if let Some(point) = route.get(index + 1) {
                    warnings.push(*point);
                }
            }
        }
    }
    let route_summary = (!map.route.is_empty()).then(|| match &check {
        Ok(flown) => {
            let total: i32 = flown.legs.iter().sum();
            (
                format!(
                    "Course OK: {} jump{}, {}.{:02} ly, {} of {} t fuel. H to jump",
                    flown.legs.len(),
                    if flown.legs.len() == 1 { "" } else { "s" },
                    total / 100,
                    total % 100,
                    flown.fuel,
                    flown.have,
                ),
                POPULATED,
            )
        }
        Err(problem) => {
            let total: i32 = legs
                .iter()
                .filter_map(|d| (ctx.report_for)(*d).map(|r| r.fuel_needed.max(0)))
                .sum();
            (course_problem(problem, total, ctx.drive_fuel), THREAT_HIGH)
        }
    });
    // The hover text scrolls on the time the pointer has rested on this star.
    let hover_seconds = match hovered_plot {
        Some(plot) => match map.hover_since {
            Some((code, since)) if code == plot.code => since.elapsed().as_secs_f64(),
            _ => {
                map.hover_since = Some((plot.code, std::time::Instant::now()));
                0.0
            }
        },
        None => {
            map.hover_since = None;
            0.0
        }
    };
    let (hover, hover_footer) = hovered_plot.map_or_else(
        || (Vec::new(), Vec::new()),
        |plot| hover_lines(&plot, map, &pairs, ctx),
    );
    let hover_ports = hovered_plot.zip(ctx.port_cache).map(|(plot, cache)| {
        if map.hover_ports.is_none_or(|(code, _)| code != plot.code) {
            map.hover_ports = Some((plot.code, PortCounts::generate(cache, plot)));
        }
        let ports = map.hover_ports.and_then(|(_, ports)| ports);
        ports.map_or_else(
            || "Docking data unavailable".to_owned(),
            PortCounts::readout,
        )
    });
    let legend: Vec<(u8, &'static str)> = vec![
        (FEDERATION, "Federation"),
        (EMPIRE, "Empire"),
        (ALLIANCE, "Alliance"),
        (INDEPENDENT, "Independent"),
    ];
    let star_glow = dots.len() <= 400;
    crate::screen::EnhancedGalaxy {
        star_glow,
        dots,
        labels,
        hovered: hovered_plot.map(|plot| (plot.x, plot.y, plot.size)),
        route,
        leg_ok,
        warnings,
        range_radius: map.range_radius(),
        home,
        home_pointer: map.home_pointer(),
        sol: map.sol(),
        sector: map.sector_text(),
        grid: map.grid_lines(),
        date: ctx.date.clone(),
        route_summary,
        hover,
        hover_ports,
        hover_footer,
        hover_seconds,
        legend,
        hint: HINT.to_vec(),
        page: None,
        missions: Vec::new(),
    }
}

/// Lines of hover text, each with its colour.
type HoverText = Vec<(String, u8)>;

/// The red the map uses for what cannot be done (the unpopulated colour).
const PROBLEM: u8 = UNPOPULATED;

/// What hovering a star says, in the right-hand panel: its name and distance from the
/// player's system, whether anyone lives there (green "Populated" or red "Unpopulated"),
/// for a populated system the original map's own text (its government, economy,
/// allegiance and population, the lines F843's people page writes) and how dangerous it
/// is to arrive in, then F869's description of the system. What the jump would need
/// (the fuel in green, or why it cannot be made in red) comes back apart, as the panel's
/// footer, which stays at the bottom while the rest scrolls.
fn hover_lines(
    plot: &Plot,
    map: &EnhancedMap,
    route: &[(u32, [i32; 3])],
    ctx: &SceneContext<'_>,
) -> (HoverText, HoverText) {
    let name = (ctx.name_of)(plot.code).unwrap_or_default();
    let distance = sector::distance(map.home, plot.position);
    let mut lines = vec![(
        format!("{name}  {}.{:02} ly", distance / 100, distance % 100),
        15,
    )];
    if let Some(tables) = ctx.systems {
        let market = tables.market(plot.code);
        let details = tables.details(plot.code);
        let expand = |selector: u16, vars: &[i32; 5]| -> Option<String> {
            let raw = (ctx.string_of)(u32::from(selector))?;
            let text =
                ffe_core::system_text::expand(&raw, vars, &|code| (ctx.string_of)(u32::from(code)));
            Some(plain_text(&text))
        };
        if market.population == 0 {
            lines.push(("Unpopulated".to_owned(), UNPOPULATED));
        } else {
            lines.push(("Populated".to_owned(), POPULATED));
            // F843's people page (`0x84b5`): the government (`0x84cb +`), economy
            // (`0x84bb +`, "Small Mining" and the like), allegiance (`0x84b7 +`) and
            // population (`0x84db +`).
            let word = details.allegiance as i32;
            let vars = [
                (word & 0x3f) + 0x84cb,
                (word & 0x3f) + 0x84bb,
                (word >> 6) + 0x84b7,
                market.population as i32 + 0x84db,
                0,
            ];
            if let Some(people) = expand(0x84b5, &vars) {
                for line in people.split(['\r', '\n']) {
                    let line = line.trim();
                    if !line.is_empty() {
                        // The original's heading is "Government Type:"; the map says
                        // just "Government:".
                        let line = line.replacen("Government Type:", "Government:", 1);
                        lines.push((line, 15));
                    }
                }
            }
            let (low, high) = tech_levels(tables, plot.code);
            lines.push((tech_text(low, high), 15));
            let (imports, exports) = trade_goods(&market.stock, ctx.commodity_name);
            lines.push((trade_text("Imports", &imports), 15));
            lines.push((trade_text("Exports", &exports), 15));
            if let Some(threat) = system_threat(plot.code, tables) {
                lines.push((format!("Danger: {}", threat.label()), threat.colour()));
            }
        }
        // F869's first dword: the system's description, as the original's console shows it.
        if let Some(description) = expand(details.words[0] as u16, &[0; 5]) {
            let description = description.replace('\r', " ");
            if !description.trim().is_empty() {
                lines.push((description, 15));
            }
        }
    }
    let footer = jump_line(plot, map, route, ctx).into_iter().collect();
    (lines, footer)
}

/// The starport tech levels, lowest first, that a populated system's ports run at, on the
/// 1 to 13 scale of the equipment thresholds (F383 offers an item once the port's tech byte
/// reaches the item's own, and the 13 items' bytes are evenly spaced). The data holds one
/// tech byte per system (F869's `+5`), so both ends agree today; the map shows a span the
/// moment a system's ports differ.
pub fn tech_levels(tables: &ffe_core::galaxy::Tables, code: u32) -> (u8, u8) {
    let level = tech_tier(tables.tech_level(code));
    (level, level)
}

/// The equipment thresholds' tech bytes (`+0x13` of the 13 distinct equipment records).
const TECH_STEPS: [u16; 13] = [19, 39, 58, 78, 98, 117, 137, 156, 176, 196, 215, 235, 255];

/// A tech byte as a level from 1 to 13: how many of the equipment steps it reaches (a port
/// below the first still counts as level 1).
pub fn tech_tier(byte: u16) -> u8 {
    TECH_STEPS
        .iter()
        .filter(|step| byte >= **step)
        .count()
        .max(1) as u8
}

/// "Tech Level: 5" for one level, "Tech Levels: 2-3" for a span.
pub fn tech_text(low: u8, high: u8) -> String {
    if low == high {
        format!("Tech Level: {low}")
    } else {
        format!("Tech Levels: {low}-{high}")
    }
}

/// The goods a system's stock string marks as imported and exported, the major ones (supply
/// class 5 or more) before the minor ones (3 or 4), as F843's economy page sorts them: a
/// good whose flag bit 3 is set is cheap and plentiful there (an export), one without it is
/// scarce and dear (an import). Illegal goods (bit 7) are the black market's, not listed.
pub fn trade_goods(
    stock: &[u8],
    name_of: &dyn Fn(usize) -> Option<String>,
) -> (Vec<String>, Vec<String>) {
    let mut imports: [Vec<String>; 2] = Default::default();
    let mut exports: [Vec<String>; 2] = Default::default();
    for (index, flags) in stock.iter().take(ffe_core::market::GOODS).enumerate() {
        if flags & 0x80 != 0 {
            continue;
        }
        let class = flags & 7;
        let rank = match class {
            5.. => 0,
            3 | 4 => 1,
            _ => continue,
        };
        let Some(name) = name_of(index) else { continue };
        let list = if flags & 8 != 0 {
            &mut exports
        } else {
            &mut imports
        };
        list[rank].push(name);
    }
    let [major, minor] = imports;
    let imports = major.into_iter().chain(minor).collect();
    let [major, minor] = exports;
    (imports, major.into_iter().chain(minor).collect())
}

/// "Imports: A, B" (or "Imports: none").
pub fn trade_text(heading: &str, goods: &[String]) -> String {
    if goods.is_empty() {
        format!("{heading}: none")
    } else {
        format!("{heading}: {}", goods.join(", "))
    }
}

/// The hover panel's layout for `body` wrapped text rows over `footer` rows pinned at the
/// bottom in `available` pixels: how many body rows show at a time, how far the text has
/// scrolled (in pixels) and the panel's height. A body that fits is not scrolled; a longer
/// one pauses at the top, moves down a pixel every [`HOVER_PIXEL_SECONDS`], pauses at the
/// end and starts again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelLayout {
    pub shown: usize,
    pub scroll: usize,
    pub height: usize,
}

pub const HOVER_ROW: usize = 9;
const HOVER_PAD: usize = 3;
/// The blank space between the scrolling text and the footer.
pub const HOVER_GAP: usize = 6;
pub const HOVER_PAUSE_SECONDS: f64 = 2.0;
/// Seconds for the text to move down one pixel.
pub const HOVER_PIXEL_SECONDS: f64 = 0.2;

pub fn hover_panel(body: usize, footer: usize, available: usize, seconds: f64) -> PanelLayout {
    hover_panel_at_row_height(body, footer, available, seconds, HOVER_ROW)
}

pub(crate) fn hover_panel_at_row_height(
    body: usize,
    footer: usize,
    available: usize,
    seconds: f64,
    row_height: usize,
) -> PanelLayout {
    let footer_px = if footer == 0 {
        0
    } else {
        HOVER_GAP + footer * row_height
    };
    let room = available.saturating_sub(2 * HOVER_PAD + footer_px) / row_height;
    let shown = body.min(room.max(1));
    let hidden = (body - shown) * row_height;
    let scroll = if hidden == 0 {
        0
    } else {
        let cycle = 2.0 * HOVER_PAUSE_SECONDS + hidden as f64 * HOVER_PIXEL_SECONDS;
        let at = seconds.max(0.0) % cycle - HOVER_PAUSE_SECONDS;
        if at <= 0.0 {
            0
        } else {
            ((at / HOVER_PIXEL_SECONDS) as usize).min(hidden)
        }
    };
    PanelLayout {
        shown,
        scroll,
        height: 2 * HOVER_PAD + shown * row_height + footer_px,
    }
}

/// The original's text as plain characters: its column-tab code (`0xfd` and the column
/// byte after it) becomes a space and the other control codes (except the line break
/// `\r`) are dropped, so "Government Type:<tab>Feudal" reads as a sentence.
pub fn plain_text(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    let mut bytes = bytes.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            0xfd => {
                bytes.next();
                text.push(' ');
            }
            b'\r' | b'\n' => text.push('\r'),
            0x20..=0x7e => text.push(char::from(byte)),
            _ => {}
        }
    }
    text
}

/// What the jump to `plot` from where the route has got to would need, or why it cannot
/// be made: out of range (a click plots a course), or too little fuel for the whole
/// route with this star on the end of it. `None` for the player's own system and for
/// a star already on the route (a click takes it off again).
fn jump_line(
    plot: &Plot,
    map: &EnhancedMap,
    route: &[(u32, [i32; 3])],
    ctx: &SceneContext<'_>,
) -> Option<(String, u8)> {
    let leg = sector::distance(map.route_end().1, plot.position);
    if leg == 0 || route.iter().any(|(code, _)| *code == plot.code) {
        return None;
    }
    let report = (ctx.report_for)(leg)?;
    if report.result < 0 && report.fuel_needed < 0 {
        return Some(course_line(plot, map, route, ctx));
    }
    if report.result < 0 {
        return Some((fuel_line(&report), PROBLEM));
    }
    // The leg alone is fine; the earlier legs may have left too little for it.
    let mut trial = route.to_vec();
    trial.push((plot.code, plot.position));
    if let Err(RouteProblem::Fuel { needed, .. }) = (ctx.check_route)(&trial) {
        return Some((format!("Insufficient Fuel ({needed}t required)"), PROBLEM));
    }
    Some((fuel_line(&report), POPULATED))
}

/// The line for a star beyond one jump: the most efficient course to it and the fuel it
/// burns, in white when the hold can pay for the route with it on the end, else why not
/// ("Out of range", in red, only when the fuel or the drive cannot get there).
fn course_line(
    plot: &Plot,
    map: &EnhancedMap,
    route: &[(u32, [i32; 3])],
    ctx: &SceneContext<'_>,
) -> (String, u8) {
    let plan = PlanContext {
        sectors: ctx.sectors,
        systems: ctx.systems,
        fuel: ctx.leg_fuel,
    };
    let star = course::Stop {
        code: plot.code,
        position: plot.position,
    };
    let Ok(stops) = map.course_to(star, &plan) else {
        return ("Out of range: no course".to_owned(), PROBLEM);
    };
    let mut trial = route.to_vec();
    trial.extend(stops.iter().map(|stop| (stop.code, stop.position)));
    // What this course burns from where the route has got to, and the whole route with it.
    let fuel_from = |start: [i32; 3], legs: &[(u32, [i32; 3])]| -> i32 {
        let mut at = start;
        legs.iter()
            .map(|(_, position)| {
                let tonnes = (ctx.leg_fuel)(sector::distance(at, *position)).unwrap_or(0);
                at = *position;
                tonnes
            })
            .sum()
    };
    let course_fuel = fuel_from(map.route_end().1, &trial[route.len()..]);
    let jumps = stops.len();
    match (ctx.check_route)(&trial) {
        Ok(_) => (format!("{jumps} jumps, {course_fuel}t of fuel"), POPULATED),
        Err(RouteProblem::Fuel { .. }) => (
            format!(
                "Out of range: need {}t, have {}t",
                fuel_from(map.home, &trial),
                ctx.drive_fuel
            ),
            PROBLEM,
        ),
        Err(_) => ("Out of range".to_owned(), PROBLEM),
    }
}

/// Why a star was not added to the route, when the hold cannot pay for the course to it.
pub fn fuel_block_message(name: &str, total: i32, have: i32) -> String {
    format!("{name} not added: the course needs {total} t of fuel and the hold has {have} t.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> EnhancedMap {
        EnhancedMap::new([0, 0, 0], 0)
    }

    #[test]
    fn the_projection_is_a_flat_top_down_view() {
        let map = map();
        // The centre maps to the view centre; z 0 is the middle of the depth range.
        assert_eq!(map.project([0, 0, 0]), (160, 79, 2));
        // x runs right, y runs up (screen y falls), and z sizes the dot.
        let (x, y, _) = map.project([0x1_0000, 0, 0]);
        assert!(x > 160 && y == 79, "{x},{y}");
        let (_, y2, _) = map.project([0, 0x1_0000, 0]);
        assert!(y2 < 79, "{y2}");
        let (_, _, big) = map.project([0, 0, 0x1_0000]);
        let (_, _, small) = map.project([0, 0, -0x1_0000]);
        assert!(big > small);
    }

    #[test]
    fn recentre_returns_to_the_home_and_opening_zoom() {
        let mut map = map();
        map.pan(0x2_0000, -0x1_0000);
        map.zoom_by(2.0);
        map.recentre();
        assert_eq!(map.centre, [0, 0]);
        assert_eq!(map.zoom, DEFAULT_ZOOM);
    }

    #[test]
    fn route_legs_measure_from_the_home_then_each_previous_point() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        map.add_waypoint(1, [0x1_0000, 0, 0]);
        map.add_waypoint(2, [0x2_0000, 0, 0]);
        map.add_waypoint(2, [0x2_0000, 0, 0]); // duplicate last: not re-added
        let legs = map.legs();
        assert_eq!(legs.len(), 2);
        assert_eq!(legs[0], sector::distance([0, 0, 0], [0x1_0000, 0, 0]));
        assert_eq!(
            legs[1],
            sector::distance([0x1_0000, 0, 0], [0x2_0000, 0, 0])
        );
    }

    #[test]
    fn removing_a_mid_route_waypoint_removes_everything_after_it() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        map.add_waypoint(1, [0x1_0000, 0, 0]);
        map.add_waypoint(2, [0x2_0000, 0, 0]);
        map.add_waypoint(3, [0x3_0000, 0, 0]);
        // Removing the middle waypoint drops it and the one after it.
        assert_eq!(map.remove_waypoint_from(2), 2);
        assert_eq!(map.route.len(), 1);
        assert_eq!(map.route[0].code, 1);
        // Removing an absent code removes nothing.
        assert_eq!(map.remove_waypoint_from(99), 0);
        assert_eq!(map.route.len(), 1);
    }

    #[test]
    fn sol_is_at_its_sector_and_reports_the_distance_from_the_view_centre() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        map.recentre();
        let (x, y, distance) = map.sol();
        let at = map.project(SOL_POSITION);
        assert_eq!((x, y), (at.0, at.1));
        assert_eq!(
            distance,
            sector::distance([0, 0, SOL_POSITION[2]], SOL_POSITION)
        );
        // Panning the view onto Sol: it is no distance from the centre, whatever
        // the player's own system.
        map.centre = [SOL_POSITION[0], SOL_POSITION[1]];
        assert_eq!(map.sol().2, 0);
    }

    #[test]
    fn a_click_adds_a_star_and_a_second_click_removes_only_that_star() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        let (a, b, c) = ([0x1_0000, 0, 0], [0x2_0000, 0, 0], [0x3_0000, 0, 0]);
        assert_eq!(map.toggle_waypoint(1, a), Toggled::Added);
        assert_eq!(map.toggle_waypoint(2, b), Toggled::Added);
        assert_eq!(map.toggle_waypoint(3, c), Toggled::Added);
        // Clicking the middle star again takes it off and leaves the others in order.
        assert_eq!(map.toggle_waypoint(2, b), Toggled::Removed);
        let codes: Vec<u32> = map.route.iter().map(|waypoint| waypoint.code).collect();
        assert_eq!(codes, [1, 3]);
        // The star the player is in is not a destination.
        assert_eq!(map.toggle_waypoint(9, [0, 0, 0]), Toggled::Ignored);
        assert_eq!(map.route.len(), 2);
    }

    #[test]
    fn the_arrow_keys_pan_by_screen_pixels() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        map.pan_pixels(10.0, 0.0);
        // Looking right moves the centre right: a star there slides toward the middle.
        let (x, _, _) = map.project([(10.0 / map.zoom) as i32, 0, 0]);
        assert!((x - 160).abs() <= 1, "{x}");
        let before = map.centre;
        map.pan_pixels(0.0, 10.0);
        assert_eq!(map.centre[0], before[0]);
        assert!(map.centre[1] > before[1], "up raises the galaxy's y");
    }

    #[test]
    fn zooming_out_merges_stars_into_coarser_cells() {
        assert_eq!(dot_cell(MAX_ZOOM), 1);
        assert_eq!(dot_cell(DEFAULT_ZOOM), 1);
        assert_eq!(dot_cell(DEFAULT_ZOOM / 2.0), 4);
        assert_eq!(dot_cell(MIN_ZOOM * 2.0), 8);
        assert_eq!(dot_cell(MIN_ZOOM), 8);
    }

    #[test]
    fn merging_keeps_the_largest_dot_of_each_cell() {
        let plot = |x, y, size| Plot {
            code: (x as u32) << 8 | y as u32,
            position: [0; 3],
            x,
            y,
            size,
            kind: 0,
        };
        let dots = [plot(0, 0, 1), plot(1, 1, 3), plot(2, 0, 2), plot(7, 7, 1)];
        let merged = merge_plots(&dots, 3);
        assert_eq!(merged.len(), 2);
        // The three dots of the first cell become the size-3 one.
        assert_eq!(merged[0].size, 3);
        assert_eq!((merged[1].x, merged[1].y), (7, 7));
        // A cell of one keeps every dot.
        assert_eq!(merge_plots(&dots, 1).len(), 4);
    }

    #[test]
    fn a_crowded_map_is_kept_within_the_dot_budget() {
        // A dense field of dots, one logical pixel apart, as the farthest
        // zoom-out draws the galaxy: the merge widens until the budget holds.
        let dots: Vec<Plot> = (0..320 * 158)
            .map(|i| Plot {
                code: i,
                position: [0; 3],
                x: i as i32 % 320,
                y: i as i32 / 320,
                size: 1 + (i % 3) as i32,
                kind: 0,
            })
            .collect();
        let merged = merged_plots(&dots, MIN_ZOOM, &std::collections::HashSet::new());
        assert!(merged.len() <= MAX_DOTS, "{}", merged.len());
        assert!(merged.len() > 100, "{}", merged.len());
        // At ordinary zoom every dot is kept.
        assert_eq!(
            merged_plots(&dots[..20], DEFAULT_ZOOM, &std::collections::HashSet::new()).len(),
            20
        );
        // A route stop or the selection keeps its dot even when a larger
        // neighbour shares its cell.
        let keep: std::collections::HashSet<u32> = [dots[0].code].into();
        let merged = merged_plots(&dots, MIN_ZOOM, &keep);
        assert!(merged.iter().any(|plot| plot.code == dots[0].code));
    }

    #[test]
    fn the_grid_follows_the_sectors_and_never_crowds() {
        for zoom in [MIN_ZOOM, 1.0 / 2048.0, DEFAULT_ZOOM, 1.0 / 128.0, MAX_ZOOM] {
            let mut map = EnhancedMap::new([0, 0, 0], 0);
            map.zoom = zoom;
            let lines = map.grid_lines();
            for vertical in [true, false] {
                let mut strong: Vec<i32> = lines
                    .iter()
                    .filter(|line| line.vertical == vertical && line.major)
                    .map(|line| line.at)
                    .collect();
                strong.sort_unstable();
                assert!(strong.len() >= 2, "{zoom}: {strong:?}");
                // A line on the sector edge at the view's centre (the world's origin).
                let centre = if vertical { 160 } else { 79 };
                assert!(strong.contains(&centre), "{zoom}: {strong:?}");
                // The strong lines are 40 to 80 pixels apart, whatever the zoom.
                for pair in strong.windows(2) {
                    let gap = pair[1] - pair[0];
                    assert!((39..=81).contains(&gap), "{zoom}: gap {gap}");
                }
                // The faint lines, when there are any, lie between them at a quarter step.
                let faint = lines
                    .iter()
                    .filter(|line| line.vertical == vertical && !line.major)
                    .count();
                assert!(faint == 0 || faint >= strong.len(), "{zoom}: {faint}");
            }
        }
        // The grid moves with the view: panning a sector shifts every line by its width.
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        let before: Vec<i32> = map
            .grid_lines()
            .iter()
            .filter(|line| line.vertical && line.major)
            .map(|line| line.at)
            .collect();
        map.pan(0x1_0000, 0);
        let after: Vec<i32> = map
            .grid_lines()
            .iter()
            .filter(|line| line.vertical && line.major)
            .map(|line| line.at)
            .collect();
        let shift = (0x1_0000 as f64 * map.zoom).round() as i32;
        assert!(
            after
                .iter()
                .all(|at| before.contains(&(at + shift)) || *at + shift > 320 || *at + shift < 0),
            "{before:?} -> {after:?}"
        );
    }

    #[test]
    fn the_originals_tab_code_reads_as_a_space() {
        // F843's people text: "Government Type:", the column tab (0xfd, column 'A'), the
        // government, a line break, then the next heading.
        let raw = b"Government Type:\xfdAFeudal\rEconomy Type:\xfdASmall Mining\x18";
        assert_eq!(
            plain_text(raw),
            "Government Type: Feudal\rEconomy Type: Small Mining"
        );
    }

    #[test]
    fn tech_bytes_map_onto_thirteen_levels_and_spans_read_as_a_range() {
        assert_eq!(tech_tier(0), 1);
        assert_eq!(tech_tier(18), 1);
        assert_eq!(tech_tier(19), 1);
        assert_eq!(tech_tier(38), 1);
        assert_eq!(tech_tier(39), 2);
        assert_eq!(tech_tier(137), 7);
        assert_eq!(tech_tier(255), 13);
        assert_eq!(tech_text(5, 5), "Tech Level: 5");
        assert_eq!(tech_text(2, 3), "Tech Levels: 2-3");
    }

    #[test]
    fn imports_and_exports_come_from_the_stock_flags_major_goods_first() {
        // Index: 0 minor import, 1 major import, 2 minor export, 3 major export,
        // 4 weak (class 2: not traded), 5 an illegal export (not listed).
        let stock = [3u8, 5, 3 | 8, 6 | 8, 2, 0x80 | 5 | 8];
        let name = |index: usize| Some(format!("G{index}"));
        let (imports, exports) = trade_goods(&stock, &name);
        assert_eq!(imports, ["G1", "G0"]);
        assert_eq!(exports, ["G3", "G2"]);
        assert_eq!(trade_text("Imports", &imports), "Imports: G1, G0");
        assert_eq!(trade_text("Exports", &[]), "Exports: none");
    }

    #[test]
    fn the_hover_panel_scrolls_slowly_only_when_the_text_is_too_long() {
        // 154 - 32 = 122 px: with a 2-row footer (6 gap + 18) and 6 padding, 10 rows fit.
        let fits = hover_panel(8, 2, 122, 50.0);
        assert_eq!((fits.shown, fits.scroll), (8, 0));
        assert_eq!(fits.height, 6 + 8 * 9 + 6 + 2 * 9);
        // Too long: the panel fills the space, the footer keeps its place, and the text
        // waits two seconds, then moves a pixel every 0.2 s to the end, waits and starts over.
        let long = |seconds| hover_panel(14, 2, 122, seconds);
        assert_eq!(long(0.0).shown, 10);
        assert_eq!(long(0.0).height, 6 + 10 * 9 + 6 + 2 * 9);
        assert_eq!(long(1.9).scroll, 0);
        assert_eq!(long(2.0 + HOVER_PIXEL_SECONDS - 0.01).scroll, 0);
        assert_eq!(long(2.0 + HOVER_PIXEL_SECONDS + 0.01).scroll, 1);
        assert_eq!(long(2.0 + 1.0 + 0.01).scroll, 5, "five pixels a second");
        // Four hidden rows are 36 pixels: 7.2 s of scrolling.
        let end = 2.0 + 36.0 * HOVER_PIXEL_SECONDS;
        assert_eq!(long(end + 0.5).scroll, 36, "rests on the last rows");
        let cycle = 2.0 * HOVER_PAUSE_SECONDS + 36.0 * HOVER_PIXEL_SECONDS;
        assert_eq!(long(cycle + 0.5).scroll, 0, "and starts again");
        // No footer: no gap.
        assert_eq!(hover_panel(3, 0, 122, 0.0).height, 6 + 27);
    }

    #[test]
    fn only_a_click_selects_a_star_and_panning_never_does() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        assert!(map.selected.is_none(), "nothing is selected on opening");
        map.pan_pixels(50.0, 20.0);
        map.pan(0x1_0000, 0x1_0000);
        map.recentre();
        assert!(map.selected.is_none(), "keys and drags only move the view");
        map.pick(7, [0x1_0000, 0x2_0000, 0], 3);
        assert_eq!(map.selected.as_ref().map(|s| s.code), Some(7));
        // The picked star stays selected while the view moves.
        map.pan_pixels(5.0, 0.0);
        map.pan(0x2_0000, 0);
        assert_eq!(map.selected.as_ref().map(|s| s.code), Some(7));
    }

    #[test]
    fn the_line_home_ends_on_the_view_and_never_on_other_text() {
        let mut map = EnhancedMap::new([0, 0, 0], 0);
        // Home at the centre: on view, the line is a stub at the centre.
        let near = map.home_pointer();
        assert!(near.on_view);
        assert_eq!(near.tip, (160, 79));
        assert_eq!(near.distance, 0);
        // Panned far away: off view, the tip is on the inset rectangle on the way home.
        map.pan_pixels(900.0, 300.0);
        let far = map.home_pointer();
        assert!(!far.on_view);
        assert!(far.distance > 0);
        let (x, y) = (f64::from(far.tip.0), f64::from(far.tip.1));
        assert!((EDGE_LEFT..=EDGE_RIGHT).contains(&x), "{x}");
        assert!((EDGE_TOP..=EDGE_BOTTOM).contains(&y), "{y}");
        // Home is left of and below the view's centre, so the tip is too.
        assert!(far.tip.0 < 160 && far.tip.1 > 79, "{:?}", far.tip);
    }

    #[test]
    fn an_edge_point_lies_on_the_inset_rectangle_in_every_direction() {
        for (dx, dy) in [
            (900, 0),
            (-900, 0),
            (0, 900),
            (0, -900),
            (500, 400),
            (-500, 400),
            (-300, -600),
            (700, -50),
        ] {
            let (x, y) = edge_point((160 + dx, 79 + dy));
            let (fx, fy) = (f64::from(x), f64::from(y));
            assert!(
                (EDGE_LEFT - 0.5..=EDGE_RIGHT + 0.5).contains(&fx),
                "{dx},{dy}: {x}"
            );
            assert!(
                (EDGE_TOP - 0.5..=EDGE_BOTTOM + 0.5).contains(&fy),
                "{dx},{dy}: {y}"
            );
            let on_edge = (fx - EDGE_LEFT).abs() < 0.6
                || (fx - EDGE_RIGHT).abs() < 0.6
                || (fy - EDGE_TOP).abs() < 0.6
                || (fy - EDGE_BOTTOM).abs() < 0.6;
            assert!(on_edge, "{dx},{dy}: {x},{y}");
        }
        assert_eq!(edge_point((160, 79)), (160, 79));
    }

    #[test]
    fn fitting_a_route_puts_every_stop_in_the_clear_part_of_the_view() {
        let mut map = EnhancedMap::new([0x1_0000, 0x1_0000, 0], 0);
        map.route.push(Waypoint {
            code: 1,
            position: [0x5_0000, 0x2_8000, 0],
            auto: true,
        });
        map.route.push(Waypoint {
            code: 2,
            position: [0x9_0000, -0x1_0000, 0],
            auto: false,
        });
        map.fit_route();
        for point in std::iter::once(map.home).chain(map.route.iter().map(|w| w.position)) {
            let (x, y, _) = map.project(point);
            assert!((20..=300).contains(&x), "x {x}");
            assert!((34..=108).contains(&y), "y {y}");
        }
        // A short route does not zoom in past the opening zoom.
        let mut near = EnhancedMap::new([0, 0, 0], 0);
        near.route.push(Waypoint {
            code: 1,
            position: [0x800, 0, 0],
            auto: false,
        });
        near.fit_route();
        assert_eq!(near.zoom, DEFAULT_ZOOM);
    }

    #[test]
    fn a_click_picks_the_nearest_dot_within_a_few_pixels() {
        let plot = |code, x, y| Plot {
            code,
            position: [0; 3],
            x,
            y,
            size: 2,
            kind: 0,
        };
        let plots = [plot(1, 100, 50), plot(2, 106, 50), plot(3, 200, 120)];
        assert_eq!(hit(&plots, 101, 50).map(|p| p.code), Some(1));
        assert_eq!(hit(&plots, 104, 50).map(|p| p.code), Some(2));
        assert_eq!(hit(&plots, 150, 90), None);
        assert_eq!(hit(&plots, 200 + HIT + 2, 120).map(|p| p.code), Some(3));
        assert_eq!(hit(&plots, 200 + HIT + 3, 120).map(|p| p.code), None);
    }

    #[test]
    fn danger_follows_the_patrol_byte_pirates_are_drawn_from() {
        assert_eq!(Threat::from_patrol(0), Threat::Safe);
        assert_eq!(Threat::from_patrol(1), Threat::Low);
        assert_eq!(Threat::from_patrol(2), Threat::Low);
        assert_eq!(Threat::from_patrol(3), Threat::Moderate);
        assert_eq!(Threat::from_patrol(4), Threat::Moderate);
        assert_eq!(Threat::from_patrol(5), Threat::High);
        assert_eq!(Threat::from_patrol(9), Threat::High);
        let colours = [
            Threat::Safe.colour(),
            Threat::Low.colour(),
            Threat::Moderate.colour(),
            Threat::High.colour(),
        ];
        for (i, a) in colours.iter().enumerate() {
            for b in &colours[i + 1..] {
                assert_ne!(a, b, "each rating has its own colour");
            }
        }
    }

    #[test]
    fn a_longer_distance_plays_a_longer_tunnel_and_sound() {
        use crate::navigation::{enhanced_transit_seconds, Transit, HYPERSPACE_RATE};
        let short = enhanced_transit_seconds(500, 1);
        let route = enhanced_transit_seconds(2000, 3);
        let far = enhanced_transit_seconds(9000, 1);
        assert!(
            short > 3.0 && short < route && route < far,
            "{short} {route} {far}"
        );
        // A very long route stops at twenty seconds.
        assert_eq!(enhanced_transit_seconds(100_000, 10), 20.0);
        // The same game time passes over the stretched real time.
        let transit = Transit {
            remaining: 2.0 * HYPERSPACE_RATE,
            total: 2.0 * HYPERSPACE_RATE,
            stretch: 4.0,
        };
        assert!((transit.real_seconds_left() - 8.0).abs() < 1.0e-9);
        let plain = Transit {
            stretch: 1.0,
            ..transit
        };
        assert!((plain.real_seconds_left() - 2.0).abs() < 1.0e-9);
    }

    #[test]
    fn a_long_tunnel_only_ever_plays_forward() {
        use crate::navigation::{Transit, HYPERSPACE_RATE};
        let natural = 2.0;
        let at = |stretch: f64, real: f64| {
            let total = natural * HYPERSPACE_RATE;
            Transit {
                total,
                remaining: total - real / stretch * HYPERSPACE_RATE,
                stretch,
            }
            .share()
        };
        // Unstretched, it is the original's share: elapsed over total, times 145.
        for real in [0.0, 0.3, 1.0, 1.5, 1.99] {
            assert!(
                (at(1.0, real) - real / natural * 145.0).abs() < 1.0e-6,
                "{real}"
            );
        }
        let rate = 145.0 / crate::navigation::TUNNEL_SECONDS;
        // Stretched to 8 s, and a long route's 12, 20 and 40 s: it starts at 0, ends at the
        // end of the tunnel, never moves backwards or jumps, runs at the tunnel's own pace in
        // the opening and closing and keeps the swirl inside its own shares.
        for whole in [8.0, 12.0, 20.0, 40.0] {
            let stretch = whole / natural;
            assert!(at(stretch, 0.0) < 1.0e-6);
            assert!(at(stretch, whole - 1.0e-6) > 144.9, "{whole}");
            let step = 0.01;
            let mut real = 0.0;
            while real + step < whole {
                let delta = at(stretch, real + step) - at(stretch, real);
                assert!(
                    delta >= -1.0e-9,
                    "{whole} s runs backwards at {real}: {delta}"
                );
                assert!(
                    delta <= rate * step * 1.0001 + 1.0e-6,
                    "{whole} s jumps by {delta} at {real}"
                );
                if (70.0..110.0).contains(&at(stretch, real)) {
                    assert!(delta < rate * step, "the swirl is slowed at {real}");
                }
                real += step;
            }
            // The opening and closing run at the tunnel's own pace.
            assert!((at(stretch, 0.5) - 0.5 * rate).abs() < 1.0e-6);
            assert!((at(stretch, whole - 0.5) - (145.0 - 0.5 * rate)).abs() < 1.0e-6);
        }
        // A jump of any length moves forward only, through the same shares.
        for seconds in [3.2, 3.9, 6.0, 12.0, 20.0] {
            let total = seconds * HYPERSPACE_RATE;
            let share = |real: f64| {
                Transit {
                    total,
                    remaining: total - real * HYPERSPACE_RATE,
                    stretch: 1.0,
                }
                .share()
            };
            let mut last = share(0.0);
            let mut real = 0.0;
            while real < seconds {
                let now = share(real);
                assert!(now >= last - 1.0e-9, "{seconds} s runs backwards at {real}");
                last = now;
                real += 0.007;
            }
            assert!(share(seconds - 1.0e-6) > 144.9);
        }
        // The animation word is the share, as before.
        let total = natural * HYPERSPACE_RATE;
        let word = Transit {
            total,
            remaining: total / 2.0,
            stretch: 1.0,
        }
        .animation();
        assert_eq!(word, ((72.0f64 as u16) << 8) & 0xff00);
        // A long transit's word keeps the share's fraction, so the slowed swirl is smooth.
        let long_total = 8.0 * HYPERSPACE_RATE;
        let long_word = |remaining: f64| {
            Transit {
                total: long_total,
                remaining,
                stretch: 1.0,
            }
            .animation()
        };
        let (early, later) = (
            long_word(long_total * 0.5),
            long_word(long_total * 0.5 - 1.0e4),
        );
        assert!(later >= early && later - early < 256, "{early} {later}");
    }
}
