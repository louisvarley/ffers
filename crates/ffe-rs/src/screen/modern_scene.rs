//! The Modern engine's side of [`Screen`]: what the flight view, the intro, the
//! galaxy map and the planets hand to the GPU renderer (`crate::modern3d`) when
//! [`Screen::capture`] is on. Ported from the sibling `ffe-rs` Modern graphics;
//! presentation only, and Classic drawing does not pass through here.

use super::*;

impl Screen {
    /// The flight view's objects for the Modern engine: the same pass FFED3D-based
    /// Modern graphics were built on. The faces are set aside as batches and the
    /// world phase ends in [`crate::modern3d::World`]. Classic never runs this; its
    /// pass is [`Screen::draw_world_pass`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_modern_world(
        &mut self,
        state: &Flight,
        views: &ViewState,
        scene: Option<&ModelViewer>,
        camera: &Camera,
        world: bool,
        eye: [i16; 2],
    ) {
        let view = views.mode;
        let camera = *camera;
        // The sky is generated; the original's background model is drawn only when
        // there is none (a lift that shuts the world out).
        if world && self.stars_visible && self.surface_sky.is_none() && self.sky_view.is_none() {
            if let Some(scene) = scene {
                let rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
                    .map(|axis| camera.direction(axis));
                let inputs = AnimationInputs::original(0, 0, &scene.shades());
                if let Ok(frame) = scene.render_scene_with(
                    BACKGROUND_MODEL,
                    rows,
                    [0.0, 0.0, BACKGROUND_DEPTH],
                    scene.light_direction(),
                    &inputs,
                ) {
                    self.draw_frame(scene, &frame);
                }
            }
        }
        // With `capture` the stars go to the modern engine as lights at their directions,
        // in a batch of their own before everything else.
        let mut stars = Vec::new();
        for index in 0..self.stars.len() {
            if !world || !self.stars_visible || self.surface_sky.is_some() {
                break;
            }
            if self.capture {
                let [x, y, z] = camera.direction(self.stars[index]);
                if z > 0.0 {
                    let colour = self.palette[12];
                    stars.push(Solid {
                        views: vec![[x, y, z].map(|c| (c * 1.0e6) as i32)].into(),
                        rgb: [(colour >> 16) as u8, (colour >> 8) as u8, colour as u8],
                        texture: None,
                        path: false,
                        outline: None,
                        flame: None,
                        sprite: Some(crate::model_viewer::Sprite {
                            size: 0,
                            halo: None,
                        }),
                    });
                }
                continue;
            }
            if let Some((x, y)) = camera.project(self.stars[index], false) {
                if y < 158 {
                    self.pixel(x, y, 12);
                }
            }
        }
        // The generated sky has its own stars.
        if !stars.is_empty() && self.sky_view.is_none() {
            self.batches.push(stars);
        }
        if world {
            // F1052 sets `DATA_008814` to 0 before F1536 draws the objects;
            // the scene's planets set it again when their haze holds the eye.
            if let Some(scene) = scene {
                scene.clear_haze_sky();
            }
            self.in_discs = true;
            self.draw_modern_discs(&camera, scene);
            self.in_discs = false;
            self.surface_sky = scene.and_then(|scene| scene.haze_sky()).map(|colour| {
                u32::from(colour[0]) << 16 | u32::from(colour[1]) << 8 | u32::from(colour[2])
            });
        } else {
            self.surface_sky = None;
        }
        // Use the current atmosphere plus the body positions, including airless surfaces.
        let near_surface = self.local_atmosphere.is_some()
            || self.discs.iter().any(|disc| {
                const NEAR_SURFACE_MM: f64 = 75_000_000.0;
                !disc.star
                    && disc.radius > 0.0
                    && distance(camera.position, disc.centre) - disc.radius
                        <= (NEAR_SURFACE_MM / crate::original_flight::UNITS_PER_FLIGHT_UNIT)
                            .max(disc.radius * 0.01)
            });
        if world
            && self.capture
            && self.dust_visible
            && self.station_tunnel.is_none()
            && !near_surface
            && self.surface_sky.is_none()
            && state.mode == Mode::Flight
            && state.death.is_none()
        {
            self.speed_dust(state, views, &camera);
        }
        // FUNC_001054 hides the player's own ship only in the front view.
        // Painter's order between the two objects: the farther one first.
        let own_ship = state.death.is_none() && view != ViewMode::Front;
        if state.system_flight && world {
            if let Some(scene) = scene {
                self.draw_system_stations(scene, state, &camera, own_ship);
            }
        }
        let ship_first = own_ship
            && world
            && !state.system_flight
            && distance(camera.position, state.position) > distance(camera.position, [0.0; 3]);
        if ship_first {
            if let Some(scene) = scene {
                self.draw_ship(scene, state, &camera);
            }
        }
        // In a system the prototype's station at the origin is not there.
        let drawn = !world
            || state.system_flight
            || scene.is_some_and(|scene| self.draw_station(scene, state, &camera));
        if !ship_first && own_ship && world && !state.system_flight {
            if let Some(scene) = scene {
                self.draw_ship(scene, state, &camera);
            }
        }
        // Placeholder wireframe when the cache has no drawable model 74.
        let vertices = [
            [-40.0, -40.0, -40.0],
            [40.0, -40.0, -40.0],
            [40.0, 40.0, -40.0],
            [-40.0, 40.0, -40.0],
            [-40.0, -40.0, 40.0],
            [40.0, -40.0, 40.0],
            [40.0, 40.0, 40.0],
            [-40.0, 40.0, 40.0],
        ];
        for (a, b) in [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ] {
            if drawn {
                break;
            }
            if let (Some(a), Some(b)) = (
                camera.project(vertices[a], true),
                camera.project(vertices[b], true),
            ) {
                self.line(a, b, 12);
            }
        }
        for (a, b) in [
            ([-14.0, -12.0, -41.0], [14.0, -12.0, -41.0]),
            ([14.0, -12.0, -41.0], [14.0, 12.0, -41.0]),
            ([14.0, 12.0, -41.0], [-14.0, 12.0, -41.0]),
            ([-14.0, 12.0, -41.0], [-14.0, -12.0, -41.0]),
        ] {
            if drawn {
                break;
            }
            if let (Some(a), Some(b)) = (camera.project(a, true), camera.project(b, true)) {
                self.line(a, b, if state.docking_requested { 17 } else { 18 });
            }
        }
        if let (Some(lift), Some(scene)) = (self.lift.take(), scene) {
            self.draw_lift(scene, &lift, &camera, eye);
            self.lift = Some(lift);
        }
        // F1776's muzzle beam, drawn with the scene on the firing frame.
        self.draw_flight_beam(state, view, scene, &camera);
        // The world phase ends here: what is drawn from now on lies over the 3-D view.
        if self.capture {
            let precipitation = self.local_atmosphere.and_then(|(local, scale)| {
                if self.lift.is_some() || state.death.is_some() {
                    return None;
                }
                let (_, shell) = self.atmospheres.get(local)?;
                let (_, climate) = self.clouds.iter_mut().find(|(index, _)| *index == local)?;
                let polluted = shell.model == crate::modern3d::POLLUTED_AIR;
                // Ordinary precipitation over snow country falls as snow.
                if !polluted
                    && self.port_cover == crate::modern_zones::Cover::Snow as u8
                    && self.weather_override == crate::modern3d::WeatherOverride::Auto
                    && climate.storm == 0.0
                {
                    climate.snow = climate.snow.max(climate.rain);
                    climate.rain = 0.0;
                }
                let (up, _) = crate::modern_weather::up(shell);
                let cover = crate::modern_weather::cloud_cover(climate, up);
                if !polluted && self.weather_override == crate::modern3d::WeatherOverride::Auto {
                    climate.mist *= 0.55 + cover * 0.45;
                }
                let strike =
                    crate::modern_weather::strike(climate, self.weather_seconds, cover, polluted);
                if let Some(strike) = strike {
                    climate.flash = strike.flash();
                    self.weather_thunder = strike.thunder();
                }
                let motion = if view == ViewMode::Missile {
                    views
                        .missile
                        .map_or(state.velocity, |missile| missile.velocity)
                } else {
                    state.velocity
                };
                let velocity = camera
                    .direction(motion)
                    .map(|v| (v * crate::original_flight::UNITS_PER_FLIGHT_UNIT / 1000.0) as f32);
                let precipitation = crate::modern_rain::Precipitation::sample(
                    view, shell, climate, scale, velocity, cover, strike,
                )?;
                precipitation.shade_clouds(climate);
                Some(precipitation)
            });
            let projection = crate::modern3d::flight_projection(crate::modern3d::VIEW_ROWS);
            let reprojection = self
                .modern_view
                .map(|previous| crate::modern3d::reprojection(previous, (camera, projection)));
            self.modern_view = Some((camera, projection));
            // What the weather has left on the ground, and the local up the snow
            // settles towards. The state is presentation only: it reads the game
            // clock and the precipitation at the eye, never a random number.
            let open_air =
                self.lift.as_ref().is_none_or(|lift| lift.world) && self.station_channel.is_none();
            let (snowing, raining) = precipitation.map_or((0.0, 0.0), |fall| {
                if fall.snow() {
                    (fall.strength(), 0.0)
                } else {
                    (0.0, fall.strength())
                }
            });
            self.weather.advance(
                self.weather_seconds,
                snowing,
                raining,
                self.port_cover == crate::modern_zones::Cover::Snow as u8,
            );
            let up = {
                let eye = camera.position;
                self.discs
                    .iter()
                    .filter(|disc| !disc.star && disc.radius > 0.0)
                    .min_by(|a, b| distance(eye, a.centre).total_cmp(&distance(eye, b.centre)))
                    .map(|disc| {
                        let toward: [f64; 3] = std::array::from_fn(|k| eye[k] - disc.centre[k]);
                        let length = toward.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
                        camera
                            .direction(toward.map(|v| v / length))
                            .map(|v| v as f32)
                    })
                    .unwrap_or([0.0, 1.0, 0.0])
            };
            let (snow, wet) = if open_air {
                (self.weather.snow, self.weather.wet)
            } else {
                (0.0, 0.0)
            };
            let clearings = self.level_ports();
            self.world = Some(crate::modern3d::World {
                port_preview: self.port_preview.clone(),
                clearings,
                batches: std::mem::take(&mut self.batches),
                city_geometry: std::mem::take(&mut self.city_geometry),
                glass_shells: std::mem::take(&mut self.glass_shells),
                footprints: std::mem::take(&mut self.footprints),
                lamps: std::mem::take(&mut self.lamps),
                settlement_glow: std::mem::take(&mut self.settlement_glow),
                batch_models: std::mem::take(&mut self.batch_models),
                batch_ship_skins: std::mem::take(&mut self.batch_ship_skins),
                facility_parts: std::mem::take(&mut self.facility_parts),
                atmospheres: std::mem::take(&mut self.atmospheres),
                local_atmosphere: self.local_atmosphere.take(),
                terrain_scales: std::mem::take(&mut self.terrain_scales),
                ground_bases: std::mem::take(&mut self.ground_bases),
                terrain_meshes: std::mem::take(&mut self.terrain_meshes),
                terrain_rivers: std::mem::take(&mut self.terrain_rivers),
                clouds: std::mem::take(&mut self.clouds),
                lights: std::mem::take(&mut self.lights),
                volumes: std::mem::take(&mut self.volumes),
                eclipses: std::mem::take(&mut self.eclipses),
                bodies: std::mem::take(&mut self.body_batches),
                star: self.star.take(),
                stellar_batches: std::mem::take(&mut self.stellar_batches),
                orbital_bodies: std::mem::take(&mut self.orbital_bodies),
                glowing: std::mem::take(&mut self.glowing),
                shared_depth: std::mem::take(&mut self.shared_depth),
                burning: std::mem::take(&mut self.burning),
                sky: self.sky_view.take(),
                bitmaps: std::mem::take(&mut self.bitmaps),
                snapshot: self.frame.clone(),
                dust: std::mem::take(&mut self.dust),
                precipitation,
                overlay: Default::default(),
                water_view: self.water_view.map(|water| crate::modern_water::WaterView {
                    moon: camera.direction(water.moon),
                    ..water
                }),
                hud: Vec::new(),
                crisp: Vec::new(),
                full_screen: false,
                intro_wordmark: false,
                title: std::mem::take(&mut self.title),
                ship_preview: false,
                // Keep the interactive console below the flight view. The imported
                // mesh has no runtime buttons or matching hit areas yet; drawing it
                // here adds an inert second dashboard above the working one.
                panel: false,
                reprojection,
                snow,
                wet,
                up,
            });
            if let Some(scene) = scene {
                let deferred = std::mem::take(&mut self.deferred);
                self.draw_shapes(scene, &deferred);
            }
            if let Some(value) = self.pending_sight_line.take() {
                self.draw_sight_line(value);
            }
        }
    }

    pub fn enable_streamed_terrain(&mut self, cache: std::sync::Arc<ffe_content::VerifiedCache>) {
        if self.intro_worlds.is_none() {
            self.intro_worlds = super::first_intro::IntroWorlds::new(&cache);
        }
        self.terrain_streamer = Some(crate::modern_terrain::TerrainStreamer::new(cache));
    }

    pub fn set_terrain_bodies(
        &mut self,
        system: u32,
        bodies: &[crate::navigation::Body],
        detail: i32,
    ) {
        if let Some(streamer) = &mut self.terrain_streamer {
            streamer.set_system(system, bodies, detail);
        }
    }

    /// Tell the terrain where this frame's spaceports stand, so the ground under
    /// them is levelled; the points to keep clear of vegetation come back.
    pub(super) fn level_ports(&mut self) -> Vec<[f32; 3]> {
        // Farther ports are small on screen and placed too coarsely to measure.
        const NEAR_MM: f64 = 30_000_000.0;
        let Some(streamer) = self.terrain_streamer.as_mut() else {
            return Vec::new();
        };
        let mut clearings = Vec::new();
        // The ground under the Elite II intro's town, levelled as under a port.
        if let Some((pose, stand)) = self.director.as_ref().and_then(|d| d.ground.as_ref()) {
            let kept = streamer.level_port(pose.origin, pose.rows, stand.iter().copied(), &[]);
            clearings.extend(kept.into_iter().map(|point| point.map(|v| v as f32)));
        }
        for (batch, parts) in &self.facility_parts {
            let Some(crate::modern_station::Geometry::Surface {
                structures,
                pads,
                pavement,
                ..
            }) = &parts.geometry
            else {
                continue;
            };
            let Some(root) = self
                .batch_models
                .get(*batch)
                .and_then(|root| *root)
                .filter(|root| root.facility)
            else {
                continue;
            };
            let origin = root.origin.map(f64::from);
            if origin.iter().map(|v| v * v).sum::<f64>().sqrt() > NEAR_MM {
                continue;
            }
            // Where the parts stand, and the corners of the larger buildings.
            let mut stand: Vec<[f64; 3]> = parts
                .children
                .iter()
                .map(|child| child.origin.map(f64::from))
                .collect();
            // The docking bays stand on the deck as much as the buildings do.
            stand.extend(pads.iter().map(|pad| pad.map(f64::from)));
            if let Some((_, meshes)) = self.city_geometry.iter().find(|(id, _)| id == batch) {
                stand.extend(
                    meshes
                        .iter()
                        .filter(|mesh| {
                            matches!(
                                mesh.map,
                                crate::modern_props::PROP_SLOT
                                    | crate::modern_props::TERMINAL_SLOT
                                    | crate::modern_props::LANDMARK_SLOT
                            )
                        })
                        .map(|mesh| mesh.origin.map(f64::from)),
                );
            }
            if let Some(pavement) = pavement {
                let at = |[x, z]: [f64; 2]| {
                    std::array::from_fn(|axis| {
                        origin[axis]
                            + 1000.0
                                * (x * f64::from(root.rows[0][axis])
                                    + z * f64::from(root.rows[2][axis]))
                    })
                };
                stand.extend(pavement.buildings.iter().map(|lot| at(lot.at)));
                stand.extend(pavement.freight.iter().map(|lot| at(lot.at)));
                if let Some(radius) = pavement.crater {
                    stand.extend(
                        [[-1., 0.], [0., -1.], [0., 1.], [1., 0.]]
                            .map(|axis| at(axis.map(|v| v * radius * 1.85))),
                    );
                }
            }
            for &(owner, [low, high]) in structures {
                let part = match owner {
                    0 => Some(&root),
                    child => parts.children.get(child - 1),
                };
                let Some(part) = part else { continue };
                for corner in 0..4 {
                    let local = [
                        if corner & 1 == 0 { low[0] } else { high[0] },
                        low[1],
                        if corner & 2 == 0 { low[2] } else { high[2] },
                    ];
                    stand.push(std::array::from_fn(|axis| {
                        f64::from(part.origin[axis])
                            + (0..3)
                                .map(|k| f64::from(part.rows[k][axis] * local[k]))
                                .sum::<f64>()
                    }));
                }
            }
            let kept = streamer.level_port(
                origin,
                root.rows.map(|axis| axis.map(f64::from)),
                stand.into_iter(),
                if pavement.is_some() { pads } else { &[] },
            );
            clearings.extend(kept.into_iter().map(|point| point.map(|v| v as f32)));
        }
        clearings
    }

    pub fn set_terrain_approach(&mut self, nav: Option<&crate::navigation::Navigator>) {
        self.arid_air = nav.map_or_else(Vec::new, |nav| {
            nav.bodies
                .iter()
                .filter(|body| body.name.eq_ignore_ascii_case("Mars"))
                .map(|body| (body.model, body.seed))
                .collect()
        });
        // The loose cover that blows over this port's concrete.
        self.port_cover = nav
            .and_then(|nav| {
                let port = nav.bodies.get(nav.target.or(nav.docked)?)?;
                let planet = nav.bodies.get(port.parent?)?;
                Some(Self::surface_cover(planet, port.position)? as u8)
            })
            .unwrap_or(0);
        self.port_names.clear();
        self.port_system_name.clear();
        if let Some(nav) = nav {
            for port in nav
                .bodies
                .iter()
                .filter(|port| port.kind == crate::navigation::Kind::Starport)
            {
                self.port_names
                    .insert((port.model, port.seed), port.name.clone());
            }
            self.port_system_name.push_str(nav.system_name());
        }
        self.terrain_approach = nav.and_then(|nav| {
            let index = nav.target.or(nav.docked)?;
            let port = nav.bodies.get(index)?;
            if !port.open_air || port.kind != crate::navigation::Kind::Starport {
                return None;
            }
            let planet = nav.bodies.get(port.parent?)?;
            let pad = nav.parked_pad_seat(index, 8000).unwrap_or(port.position);
            let relative: [f64; 3] =
                std::array::from_fn(|k| (pad[k] - planet.position[k]) as f64 / 1000.0);
            let eye = Self::body_local_rows(planet.orientation)?
                .map(|axis| axis.into_iter().zip(relative).map(|(a, b)| a * b).sum());
            Some((planet.model, planet.seed, eye))
        });
    }

    #[cfg(test)]
    pub(crate) fn delay_terrain_tiles(&mut self, delay: bool) {
        self.terrain_streamer.as_mut().unwrap().delay_tiles = delay;
    }

    /// The last flight view's set-aside faces, for the modern engine; `None` unless
    /// [`Self::capture`] was on and the frame showed the flight view.
    pub fn world(&self) -> Option<&crate::modern3d::World> {
        self.world.as_ref()
    }

    /// Modern's sky behind a screen that has no flight camera (the intro, the hyperspace
    /// tunnel, the tombstone): the galaxy lies a little aslant, its centre to the right.
    /// Where the frame shows `key` the sky is seen.
    pub(super) fn show_still_sky(&mut self, key: u32) {
        if !self.capture {
            return;
        }
        let (sin, cos) = 0.38_f32.sin_cos();
        self.sky_view = Some(crate::modern3d::SkyView {
            rows: [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]],
            key,
            stars: self.stars_visible,
        });
    }

    /// Start a whole screen drawn from one model (the intro, the tombstone): nothing set aside
    /// for the modern engine yet.
    pub(super) fn begin_scene(&mut self) {
        self.world = None;
        self.modern_view = None;
        self.batches.clear();
        self.batch_models.clear();
        self.batch_ship_skins.clear();
        self.city_geometry.clear();
        self.footprints.clear();
        self.glass_shells.clear();
        self.lamps.clear();
        self.settlement_glow = 0.0;
        self.facility_parts.clear();
        self.atmospheres.clear();
        self.local_atmosphere = None;
        self.terrain_scales.clear();
        self.ground_bases.clear();
        self.terrain_meshes.clear();
        self.terrain_rivers.clear();
        self.clouds.clear();
        self.lights.clear();
        self.volumes.clear();
        self.eclipses.clear();
        self.body_batches.clear();
        self.casters.clear();
        self.star = None;
        self.stellar_batches.clear();
        self.orbital_bodies.clear();
        self.dust.clear();
        self.glowing.clear();
        self.shared_depth.clear();
        self.burning.clear();
        self.sky_view = None;
        self.bitmaps.clear();
        self.deferred.clear();
    }

    /// End such a screen's world phase (`capture` only): what was set aside becomes the modern
    /// engine's [`crate::modern3d::World`], and the shapes the objects draw
    /// over their faces are drawn over it.
    pub(super) fn end_scene(&mut self, viewer: &ModelViewer, full_screen: bool) {
        self.world = Some(self.collect_world(full_screen));
        let deferred = std::mem::take(&mut self.deferred);
        self.draw_shapes(viewer, &deferred);
    }

    /// What has been set aside, over the frame as it stands, as one
    /// [`crate::modern3d::World`].
    pub(super) fn collect_world(&mut self, full_screen: bool) -> crate::modern3d::World {
        let clearings = self.level_ports();
        crate::modern3d::World {
            port_preview: self.port_preview.clone(),
            clearings,
            batches: std::mem::take(&mut self.batches),
            city_geometry: std::mem::take(&mut self.city_geometry),
            glass_shells: std::mem::take(&mut self.glass_shells),
            footprints: std::mem::take(&mut self.footprints),
            lamps: std::mem::take(&mut self.lamps),
            settlement_glow: std::mem::take(&mut self.settlement_glow),
            batch_models: std::mem::take(&mut self.batch_models),
            batch_ship_skins: std::mem::take(&mut self.batch_ship_skins),
            facility_parts: std::mem::take(&mut self.facility_parts),
            atmospheres: std::mem::take(&mut self.atmospheres),
            local_atmosphere: self.local_atmosphere.take(),
            terrain_scales: std::mem::take(&mut self.terrain_scales),
            ground_bases: std::mem::take(&mut self.ground_bases),
            terrain_meshes: std::mem::take(&mut self.terrain_meshes),
            terrain_rivers: std::mem::take(&mut self.terrain_rivers),
            clouds: std::mem::take(&mut self.clouds),
            lights: std::mem::take(&mut self.lights),
            volumes: std::mem::take(&mut self.volumes),
            eclipses: std::mem::take(&mut self.eclipses),
            bodies: std::mem::take(&mut self.body_batches),
            star: self.star.take(),
            stellar_batches: std::mem::take(&mut self.stellar_batches),
            orbital_bodies: std::mem::take(&mut self.orbital_bodies),
            glowing: std::mem::take(&mut self.glowing),
            shared_depth: std::mem::take(&mut self.shared_depth),
            burning: std::mem::take(&mut self.burning),
            sky: self.sky_view.take(),
            bitmaps: std::mem::take(&mut self.bitmaps),
            snapshot: self.frame.clone(),
            dust: Vec::new(),
            precipitation: None,
            overlay: Default::default(),
            water_view: None,
            hud: Vec::new(),
            crisp: Vec::new(),
            full_screen,
            intro_wordmark: false,
            title: std::mem::take(&mut self.title),
            ship_preview: false,
            panel: false,
            reprojection: None,
            snow: 0.0,
            wet: 0.0,
            up: [0.0, 1.0, 0.0],
        }
    }

    /// [`Self::draw_frame`] for a whole scene in one model (the intro's model 176 runs its
    /// nebula, planet, asteroids and ship as children in one queue). The original layers those by
    /// painter order alone: the nebula's quads come first but lie far nearer in view space than
    /// the planet drawn over them. So with [`Self::capture`] a new batch (drawn over the last)
    /// starts wherever a face lies clearly behind the faces already in the batch, where the GPU's
    /// depth test would otherwise reverse the original's order. Projected atmosphere rings
    /// get their own layer so they can stay in order with the surrounding Modern geometry.
    pub(super) fn draw_frame_layered(
        &mut self,
        viewer: &ModelViewer,
        frame: &Frame,
        model: u32,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
    ) {
        if !self.capture {
            self.draw_shapes(viewer, &frame.shapes);
            return;
        }
        // How much farther than the nearest face so far a face must be to start a new layer:
        // well past the ordering slack within one object.
        const BEHIND: i64 = 2;
        let ring = |index: usize| {
            frame
                .solids
                .get(index)
                .and_then(Option::as_ref)
                .is_some_and(|solid| solid.views.is_empty())
        };
        let surface = |index| frame.surface_faces.get(index).copied().flatten();
        let shells: Vec<_> = frame
            .surface_poses
            .iter()
            .enumerate()
            .map(|(index, pose)| {
                let shell = frame
                    .atmospheres
                    .iter()
                    .find(|shell| shell.model == pose.model && shell.centre == pose.origin)?;
                let last = (0..frame.shapes.len())
                    .rfind(|&shape| surface(shape) == Some(index) && !ring(shape))?;
                Some((last, shell))
            })
            .collect();
        let owner = |index: usize| frame.shape_owners.get(index).copied().unwrap_or(0);
        let modern_atmosphere =
            |index| ring(index) && surface(index).is_some_and(|id| shells[id].is_some());
        let replaced_background = |index| {
            modern_atmosphere(index)
                || owner(index)
                    .checked_sub(1)
                    .and_then(|child| frame.render_children.get(child))
                    .is_some_and(|child| matches!(child.model, 315 | 316 | 444))
        };
        let mut solids: Vec<Option<Solid>> = frame
            .shapes
            .iter()
            .enumerate()
            .map(|(index, shape)| {
                if replaced_background(index) {
                    return None;
                }
                let solid = frame.solids.get(index)?.as_ref()?;
                if !ring(index) {
                    let mut solid = solid.clone();
                    if model == crate::front_end::MODEL_FIRST
                        && solid.rgb[0] == solid.rgb[1]
                        && solid.rgb[1] == solid.rgb[2]
                    {
                        let tone = f32::from(solid.rgb[0]) / 255.0;
                        // Dark graphite under satin lettering, using the
                        // original's distinction between the slab and glyphs.
                        solid.rgb = if tone < 0.35 {
                            [148.0, 173.0, 202.0].map(|peak| (peak * tone) as u8)
                        } else {
                            [231.0, 241.0, 252.0].map(|peak| (peak * tone.sqrt()) as u8)
                        };
                    }
                    return Some(solid);
                }
                // F1877 has already projected the ring. Give its screen-space
                // corners a common depth in a separate painter layer.
                let (points, rgb, texture) = match shape {
                    Shape::Textured(face) => (
                        &face.points,
                        [255; 3],
                        Some(viewer.solid_texture(face, None)?),
                    ),
                    Shape::Fill(points, rgb) => (points, *rgb, None),
                    Shape::Gouraud(points, colours) => (points, *colours.first()?, None),
                    _ => return None,
                };
                Some(Solid {
                    views: points
                        .iter()
                        .map(|&(x, y)| [(x - 160) * 4, (79 - y) * 4, 1024])
                        .collect(),
                    rgb,
                    texture,
                    ..solid.clone()
                })
            })
            .collect();
        // The shapes `draw_frame` leaves in the frame, other than those it draws over the batches.
        let background = (0..frame.shapes.len())
            .rev()
            .find(|&index| {
                !replaced_background(index)
                    && solids[index].is_none()
                    && !matches!(
                        frame.shapes[index],
                        Shape::Point(..) | Shape::Spans(..) | Shape::Label(..) | Shape::Line(..)
                    )
            })
            .map_or(0, |index| index + 1);
        // A showcase scene (the intros) has no classic backdrop to leave behind: its planets are
        // drawn by the Modern engine, and a face with no solid (a degenerate polygon of a ship)
        // must not push the ship's other faces out of the Modern frame, where they would be
        // drawn as the classic ship beside its replacement.
        let background = if self.showcase { 0 } else { background };
        solids[..background].fill(None);
        let mut start = 0;
        let mut nearest: Option<i64> = None;
        for index in 0..=frame.shapes.len() {
            let near = solids
                .get(index)
                .and_then(Option::as_ref)
                .and_then(|solid| solid.views.iter().map(|v| i64::from(v[2])).min());
            let end = index == frame.shapes.len();
            let boundary =
                index > start && (ring(index) != ring(start) || surface(index) != surface(start));
            if end
                || boundary
                || matches!((near, nearest), (Some(z), Some(n)) if n > 0 && z > n * BEHIND)
            {
                let visible = (start..index).filter(|&shape| !replaced_background(shape));
                let layer = Frame {
                    shapes: visible
                        .clone()
                        .map(|shape| frame.shapes[shape].clone())
                        .collect(),
                    solids: visible.clone().map(|shape| solids[shape].clone()).collect(),
                    light: frame.light,
                    origin: frame.origin,
                    atmospheres: surface(start)
                        .filter(|_| !ring(start))
                        .and_then(|id| shells[id])
                        .filter(|(last, _)| (start..index).contains(last))
                        .map(|(_, shell)| shell.clone())
                        .into_iter()
                        .collect(),
                    ..Frame::default()
                };
                let first = self.batches.len();
                let terrain = surface(start).filter(|_| !ring(start));
                if let Some(surface) = terrain {
                    let pose = &frame.surface_poses[surface];
                    self.draw_surface_frame(viewer, &layer, pose);
                } else {
                    self.draw_frame_model(viewer, &layer, model, rows, origin);
                    let owners = visible.filter(|&shape| solids[shape].is_some()).map(owner);
                    self.record_child_placements(first, frame, owners);
                }
                start = index;
                nearest = None;
            }
            if let Some(z) = near {
                nearest = Some(nearest.map_or(z, |n| n.min(z)));
            }
        }
    }

    fn draw_surface_frame(
        &mut self,
        viewer: &ModelViewer,
        frame: &Frame,
        pose: &crate::model_viewer::SurfacePose,
    ) {
        let first = self.batches.len();
        let axes = pose.axes.map(|axis| {
            let axis = axis.map(f64::from);
            let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0);
            axis.map(|v| v / length)
        });
        self.draw_frame_model(viewer, frame, pose.model, axes, pose.origin.map(f64::from));
        if self.batches.len() > first && !self.body_batches.contains(&first) {
            self.body_batches.push(first);
        }
    }

    /// One object of a Modern frame: its model faces are set aside as one batch.
    pub(super) fn capture_frame(&mut self, viewer: &ModelViewer, frame: &Frame) {
        let mut batch = Vec::new();
        for (index, shape) in frame.shapes.iter().enumerate() {
            match frame.solids.get(index).and_then(Option::as_ref) {
                None if old_wheel(frame, index) => {}
                Some(solid) => {
                    if let Some(texture) = &solid.texture {
                        let id = texture.bitmap & 0xfff;
                        if !self.bitmaps.iter().any(|known| known.bitmap == id) {
                            let remembered = self.bitmap_memory.iter().find(|b| b.bitmap == id);
                            let made = match remembered {
                                Some(known) => Some(known.clone()),
                                None => viewer.bitmap_indices(texture).map(|(indices, masked)| {
                                    let made = crate::modern3d::WorldBitmap {
                                        bitmap: id,
                                        width: texture.width,
                                        height: texture.height,
                                        indices: indices.into(),
                                        masked,
                                    };
                                    self.bitmap_memory.push(made.clone());
                                    made
                                }),
                            };
                            self.bitmaps.extend(made);
                        }
                    }
                    batch.push(solid.clone());
                }
                // Lights, particles and labels an object draws after its faces lie over
                // them; its other shapes (a planet's atmosphere ring) stay behind.
                None if !batch.is_empty()
                    && matches!(
                        shape,
                        Shape::Point(..) | Shape::Spans(..) | Shape::Label(..) | Shape::Line(..)
                    ) =>
                {
                    self.deferred.push(shape.clone())
                }
                // A ship's landing gear is a beam (opcode 17): a 2-D outline with no face
                // of its own. FFED3D's ship mesh carries its own undercarriage, so the
                // classic one is left out rather than painted beside it.
                None if self.capture_ship && matches!(shape, Shape::Polygon(..)) => {}
                None => self.draw_shapes(viewer, std::slice::from_ref(shape)),
            }
        }
        if !batch.is_empty() || !frame.atmospheres.is_empty() {
            let index = self.batches.len();
            self.batches.push(batch);
            self.batch_models.resize(self.batches.len(), None);
            self.atmospheres.extend(
                frame
                    .atmospheres
                    .iter()
                    // Modern shows rocks as airless: a black sky over them.
                    .filter(|shell| !(112..=122).contains(&shell.model))
                    .map(|shell| (index, shell.clone())),
            );
            self.lights.extend(frame.light.map(|light| (index, light)));
            if std::mem::take(&mut self.emissive) {
                self.glowing.push(index);
            }
            if std::mem::take(&mut self.on_fire) {
                self.burning.push(index);
            }
            if self.in_discs {
                self.body_batches.push(index);
            }
            if let (false, Some(origin)) = (self.in_discs, frame.origin) {
                self.record_eclipse(index, origin.map(f64::from));
            }
        }
    }

    pub(super) fn record_eclipse(&mut self, index: usize, origin: [f64; 3]) {
        let alignment = |centre: [f64; 3]| {
            self.star.as_ref().map_or(0.0, |star| {
                let distance = centre.iter().map(|c| c * c).sum::<f64>().sqrt();
                centre
                    .iter()
                    .zip(star.direction)
                    .map(|(c, d)| c * f64::from(d))
                    .sum::<f64>()
                    / distance.max(1.0)
            })
        };
        let Some(star) = self
            .casters
            .iter()
            .filter(|caster| caster.2)
            .max_by(|a, b| alignment(a.0).total_cmp(&alignment(b.0)))
        else {
            return;
        };
        let place = origin.map(|v| v / self.object_scale);
        let bodies: Vec<_> = self
            .casters
            .iter()
            .filter(|caster| !caster.2)
            .map(|caster| (caster.0, caster.1))
            .collect();
        let seen = crate::modern3d::sunlight(place, &bodies, (star.0, star.1));
        if seen < 1.0 {
            self.eclipses.push((index, seen));
        }
    }

    /// [`Self::draw_frame`] for an object whose model slot may have an FFED3D replacement:
    /// record the object's model and view-space placement for every batch it adds.
    pub(super) fn draw_frame_model(
        &mut self,
        viewer: &ModelViewer,
        frame: &Frame,
        model: u32,
        rows: [[f64; 3]; 3],
        origin: [f64; 3],
    ) {
        let before = self.batches.len();
        let ship = (crate::ships::FIRST_SHIP..=crate::ships::LAST_SHIP).contains(&model);
        let was_ship = std::mem::replace(&mut self.capture_ship, ship);
        self.draw_frame(viewer, frame);
        self.capture_ship = was_ship;
        if self.batches.len() > before {
            let placement = crate::modern3d::Replacement {
                model,
                animation_word: frame.animation_word,
                facility: false,
                rows: rows.map(|row| row.map(|v| v as f32)),
                origin: origin.map(|v| v as f32),
            };
            for entry in self.batch_models.iter_mut().skip(before) {
                *entry = Some(placement);
            }
        }
    }

    fn record_child_placements(
        &mut self,
        first: usize,
        frame: &Frame,
        owners: impl Iterator<Item = usize>,
    ) {
        if self.batches.len() > first && !frame.render_children.is_empty() {
            let owners = owners.collect();
            let children = frame
                .render_children
                .iter()
                .map(|child| crate::modern3d::Replacement {
                    model: u32::from(child.model),
                    animation_word: child.animation_word,
                    facility: false,
                    origin: child.position.map(|v| v as f32),
                    rows: std::array::from_fn(|r| {
                        std::array::from_fn(|k| {
                            child.matrix[r * 3 + k] as f32 / 2_147_483_648.0
                                * 2.0_f32.powi(child.scale_delta)
                        })
                    }),
                })
                .collect();
            self.facility_parts.insert(
                first,
                crate::modern3d::FacilityParts {
                    owners,
                    children,
                    geometry: None,
                    cover: 0,
                    banner: None,
                },
            );
        }
    }

    /// The modern engine's speed dust (presentation only: its own hash, never the game's random
    /// numbers). Motes are fixed in the ship's own frame all round it, in layers each
    /// [`DUST_SPREAD`] times as far apart as the last, as many as any speed needs. The speed
    /// sets a visual pace ([`dust_pace`]), so each higher speed and time step looks a little
    /// faster than the last without turning into a storm. The layers nearest that pace are
    /// blended, their weights summing to one, so the field keeps its density as they hand over;
    /// the closest layer fades in from about 50 m/s. Each mote is a streak from where it is to
    /// where it was a frame or so ago, never looking longer than [`DUST_LONGEST`]; faster dust is
    /// fainter, and motes fade out as they reach the ship. Paused, nothing moves.
    fn speed_dust(&mut self, state: &Flight, views: &ViewState, camera: &Camera) {
        let now = std::time::Instant::now();
        let clock = self
            .dust_clock
            .map_or(0.0, |then| now.duration_since(then).as_secs_f64());
        let real = self.dust_step.take().unwrap_or(clock).clamp(0.0, 0.1);
        self.dust_clock = Some(now);
        let console = views.console;
        let rate = if console.paused {
            0.0
        } else {
            let table = crate::console::TIME_ACCELERATION;
            // Spread the old second step's dust pace across all five meter steps.
            let max_dust_rate = f64::from(table[1]) / f64::from(table[0]);
            let fraction =
                console.acceleration.min(table.len() - 1) as f64 / (table.len() - 1) as f64;
            max_dust_rate.powf(fraction * fraction)
        };
        let moved = state.velocity.map(|v| v * real * rate);
        for (travel, step) in self.dust_travel.iter_mut().zip(moved) {
            *travel += step;
        }
        let length = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>().sqrt();
        let speed = length(state.velocity) * rate;
        let step = length(moved);
        let smooth = |low: f64, high: f64, x: f64| {
            let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        // The closest layer's pace (log2 of spacings a second), and the pace the dust shows.
        let octaves = DUST_SPREAD.log2();
        let pace0 = (speed / DUST_CELL).max(1.0e-9).log2();
        let shown = dust_pace(pace0);
        // The layers nearest that pace, weighted by how near (summing to one).
        let nearest = ((pace0 - shown) / octaves).round().max(0.0) as usize;
        let layers: Vec<(usize, f64)> = (nearest.saturating_sub(1)..=nearest + 1)
            .map(|layer| {
                let off = (pace0 - octaves * layer as f64 - shown) / 1.4;
                (layer, (-off * off).exp())
            })
            .collect();
        let total: f64 = layers.iter().map(|(_, w)| w).sum();
        let arrive = smooth(-1.0, 1.0, pace0);
        // Faster dust trails a little farther and is fainter, so speed never fills the view.
        let fast = smooth(2.5, 5.0, shown);
        let strength = 1.8 - 0.55 * fast;
        let frames = 1.0 + 0.8 * fast;
        for (layer, share) in layers {
            let weight = arrive * share / total.max(1.0e-9);
            if weight <= 0.02 {
                continue;
            }
            let cell = DUST_CELL * DUST_SPREAD.powi(layer as i32);
            let reach = f64::from(DUST_REACH) * cell;
            // Each streak is drawn at its own scale (a projection does not change with one).
            let scale = 1.0e5 / cell;
            let trail = if step > 0.0 {
                (frames * step).min(0.6 * cell) / step
            } else {
                0.0
            };
            let base = self.dust_travel.map(|c| (c / cell).floor() as i64);
            let span = -i64::from(DUST_REACH)..=i64::from(DUST_REACH);
            for dz in span.clone() {
                for dy in span.clone() {
                    for dx in span.clone() {
                        let at = [base[0] + dx, base[1] + dy, base[2] + dz];
                        let hash = dust_hash(at, layer);
                        if (hash >> 56) as f64 >= DUST_CHANCE * 256.0 {
                            continue;
                        }
                        let part = |shift: u32| ((hash >> shift) & 0xffff) as f64 / 65_536.0;
                        let offset: [f64; 3] = std::array::from_fn(|k| {
                            (at[k] as f64 + part(16 * k as u32)) * cell - self.dust_travel[k]
                        });
                        let away = length(offset) / reach;
                        // Mostly faint motes with a few brighter ones; none by the ship, where
                        // one would sweep across the whole view.
                        let alpha = weight
                            * strength
                            * (1.0 - smooth(0.75, 1.0, away))
                            * smooth(0.06, 0.25, away)
                            * (0.45 + 0.55 * part(48) * part(48));
                        if alpha <= 0.01 {
                            continue;
                        }
                        let head = camera.direction(offset);
                        if head[2] <= 0.0 {
                            continue;
                        }
                        let tail = dust_tail(
                            head,
                            camera.direction(std::array::from_fn(|k| offset[k] + moved[k] * trail)),
                        );
                        self.dust.push(crate::modern3d::DustStreak {
                            head: head.map(|c| (c * scale) as f32),
                            tail: tail.map(|c| (c * scale) as f32),
                            alpha: alpha as f32,
                            near: (1.0 - away).clamp(0.0, 1.0) as f32,
                        });
                    }
                }
            }
        }
    }

    /// A star's colour, from its model drawn head-on close by in a fixed light, once per star
    /// ([`star_hue`]); white when the model draws nothing.
    pub(super) fn star_colour(&mut self, viewer: &ModelViewer, model: u32, seed: u32) -> [u8; 3] {
        if let Some(rgb) = self.star_colours.get(&(model, seed)) {
            return *rgb;
        }
        let mut rgb = STAR_WHITE;
        if viewer.find(model).is_some() {
            viewer.surface_extent.set(0.0);
            let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let _ = viewer.render_scene(model, unit, [0.0, 0.0, 1.0e6], [0.0, 0.0, 1.0]);
            let radius = viewer.surface_extent.get();
            if radius > 0.0 {
                // Four radii away, kept inside the 32-bit view space as the flight view keeps it.
                let shrink = (radius * 4.0 / 1.0e9)
                    .max(radius / 16_777_216.0)
                    .max(1.0)
                    .log2()
                    .ceil()
                    .min(16.0);
                let shrunk = 0.5_f64.powf(shrink);
                viewer.surface_seed.set(seed);
                let mut inputs = AnimationInputs::test(0);
                inputs.globals[2] = seed as u16;
                inputs.globals[3] = (seed >> 16) as u16;
                let rows = unit.map(|axis| axis.map(|v| v * shrunk));
                if let Ok(frame) = viewer.render_scene_with(
                    model,
                    rows,
                    [0.0, 0.0, radius * 4.0 * shrunk],
                    [0.0; 3],
                    &inputs,
                ) {
                    rgb = star_hue(&frame).unwrap_or(STAR_WHITE);
                }
            }
        }
        self.star_colours.insert((model, seed), rgb);
        rgb
    }

    /// A map page fills the view, so the Modern speed and altitude readouts
    /// would sit on its own text.
    pub(super) fn clear_modern_readouts(&mut self) {
        if let Some(dashboard) = self.modern_dashboard.as_mut() {
            dashboard.speeds.clear();
            dashboard.altitude.clear();
        }
    }

    pub(super) fn draw_modern_galaxy(
        &mut self,
        viewer: &ModelViewer,
        map: &MapScene,
        mut vectors: crate::galaxy_map::MapVectors,
    ) {
        const FOOTER: usize = 120;
        self.frame[..320 * VIEW_HEIGHT].fill(0x050506);
        self.batches = vectors.batches;
        self.end_scene(viewer, false);
        self.frame[320 * FOOTER..320 * VIEW_HEIGHT].fill(0x0d1927);
        self.frame[320 * FOOTER..320 * (FOOTER + 1)].fill(0x273e53);
        self.clear_modern_readouts();
        if let Some(dashboard) = self.modern_dashboard.as_mut() {
            dashboard.messages.clear();
        }

        // Give the star nearest the reticle first claim on label space.
        vectors
            .labels
            .sort_by_key(|&((x, y), _)| (x - 160).abs() + (y - 79).abs());
        let mut labels = Vec::<[i32; 4]>::new();
        let radius = crate::galaxy_map::CROSSHAIR_RADIUS + 2;
        if let Some([x, y]) = vectors.crosshair {
            labels.push([x - radius, y - radius, x + radius, y + radius]);
        }
        for ((x, y), label) in vectors.labels {
            let width: i32 = label
                .iter()
                .filter_map(|&code| self.font.advance(code))
                .map(|advance| advance as i32)
                .sum();
            let positions = [
                (x + 2, y + 2),
                (x + 2, y - 8),
                (x - width - 2, y + 2),
                (x + radius + 2, y + 2),
            ];
            if let Some((left, top)) = positions.into_iter().find(|&(left, top)| {
                left >= 3
                    && top >= 2
                    && left + width < 317
                    && top + 9 < FOOTER as i32
                    && labels
                        .iter()
                        .all(|&[a, b, c, d]| left > c || top > d || left + width < a || top + 9 < b)
            }) {
                labels.push([left - 2, top, left + width + 2, top + 9]);
                self.map_outline_text(left, top, &label, 15, FOOTER as i32);
            }
        }
        self.map_outline_text(6, 126, map.sector.as_bytes(), 15, VIEW_HEIGHT as i32);
        if let Some(fuel) = &map.fuel {
            for (row, line) in self.wrap_text(fuel, 119).iter().take(2).enumerate() {
                self.map_outline_text(
                    6,
                    138 + row as i32 * 8,
                    line.as_bytes(),
                    15,
                    VIEW_HEIGHT as i32,
                );
            }
        }
        let details: Vec<_> = map
            .info
            .split('\r')
            .flat_map(|line| self.wrap_text(line, 181))
            .take(4)
            .collect();
        for (row, line) in details.iter().enumerate() {
            self.map_outline_text(
                131,
                123 + row as i32 * 8,
                line.as_bytes(),
                15,
                VIEW_HEIGHT as i32,
            );
        }
    }

    pub fn modern_dashboard(&self) -> Option<&crate::modern_panel::Dashboard> {
        self.modern_dashboard.as_ref()
    }

    /// Planets and moons as shaded discs, the farthest first (a stand-in for the
    /// surface renderer: size, position and phase are right, the surface is not).
    pub(super) fn draw_modern_discs(&mut self, camera: &Camera, viewer: Option<&ModelViewer>) {
        let mut order: Vec<(f64, Disc)> = self
            .discs
            .iter()
            .map(|d| (camera.point(d.centre)[2], *d))
            .collect();
        // Select by received irradiance, independent of camera heading. This is
        // the primary light until the renderer can accumulate all stellar sources.
        let primary = self
            .capture
            .then(|| {
                self.discs
                    .iter()
                    .copied()
                    .filter(|disc| disc.star)
                    .filter_map(|disc| {
                        let ahead = camera.point(disc.centre);
                        let distance = ahead.iter().map(|c| c * c).sum::<f64>().sqrt();
                        (distance > 0.0).then_some((disc, ahead, distance))
                    })
                    .max_by(|a, b| {
                        let flux = |disc: Disc, distance| {
                            crate::modern3d::stellar_irradiance(
                                disc.radius,
                                distance,
                                disc.temperature,
                            )
                        };
                        flux(a.0, a.2).total_cmp(&flux(b.0, b.2))
                    })
            })
            .flatten();
        let mut terrain_candidates = Vec::new();
        if let Some(streamer) = self.terrain_streamer.as_mut().filter(|_| self.capture) {
            let mut nearby: Vec<_> = self
                .discs
                .iter()
                .filter_map(|disc| {
                    let key = disc
                        .model
                        .filter(|(model, _)| (118..=133).contains(model))?;
                    let radius = viewer
                        .and_then(|viewer| {
                            let units = viewer.world_units_per_model_unit(key.0)?;
                            Some(
                                viewer.surface_radius(key.0) * units
                                    / crate::original_flight::UNITS_PER_FLIGHT_UNIT,
                            )
                        })
                        .map_or(disc.radius, |surface| surface.max(disc.radius));
                    let ahead = camera.point(disc.centre);
                    let [x, y, z] = ahead;
                    let bound = radius * 1.25;
                    let relative_distance = distance(camera.position, disc.centre) / radius;
                    // Keep the local world's cache across a turn away from the ground.
                    if relative_distance > 1.2
                        && (z + bound <= 0.0
                            || x.abs() * 1.6 > z + 1.9 * bound
                            || y.abs() * 2.0 > z + 2.3 * bound)
                    {
                        return None;
                    }
                    Some((relative_distance, key))
                })
                .collect();
            nearby.sort_by(|a, b| a.0.total_cmp(&b.0));
            terrain_candidates.extend(nearby.into_iter().take(3).map(|(_, key)| key));
            streamer.begin_frame(&terrain_candidates);
        }
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (z, disc) in order {
            if self.capture && disc.star {
                let ahead = camera.point(disc.centre);
                let distance = ahead.iter().map(|c| c * c).sum::<f64>().sqrt();
                if distance > 0.0 {
                    let star = self.stellar_view(disc, viewer, ahead, distance);
                    if primary.is_some_and(|(primary, _, _)| primary.centre == disc.centre) {
                        self.star = Some(star.clone());
                    }
                    let batch = (z > 0.0).then_some(self.batches.len());
                    self.stellar_batches.push((batch, star));
                    if batch.is_some() {
                        self.body_batches.push(self.batches.len());
                        self.batches.push(Vec::new());
                    }
                }
                continue;
            }
            let light = if !disc.star {
                primary.map_or(disc.light, |(star, _, _)| {
                    let delta: [f64; 3] = std::array::from_fn(|k| disc.centre[k] - star.centre[k]);
                    let distance = delta.iter().map(|c| c * c).sum::<f64>().sqrt();
                    if distance > 0.0 {
                        delta.map(|c| c / distance)
                    } else {
                        disc.light
                    }
                })
            } else {
                disc.light
            };
            // Gas-giant models supply the rings around the indexed globe.
            let ringed_giant = disc
                .model
                .is_some_and(|(model, _)| (134..=137).contains(&model));
            let distant = self.capture
                && !disc.star
                && z > 0.0
                && disc.radius * 256.0 < z * 2.0
                && !ringed_giant;
            // The real surface when the model fits the view space at this range.
            if let (false, Some((model, seed)), Some(viewer)) = (distant, disc.model, viewer) {
                // The planet's radius in the model's units is its surface axes' length;
                // one render at the origin reads it (the model's vertices reach farther).
                if viewer.find(model).is_some() {
                    let radius = if self.capture {
                        viewer.surface_radius(model)
                    } else {
                        viewer.surface_extent.set(0.0);
                        let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                        let _ =
                            viewer.render_scene(model, unit, [0.0, 0.0, 1.0e6], [0.0, 0.0, 1.0]);
                        viewer.surface_extent.get()
                    };
                    if radius > 0.0 {
                        let factor = viewer
                            .world_units_per_model_unit(model)
                            .map(|unit| crate::original_flight::UNITS_PER_FLIGHT_UNIT / unit)
                            .unwrap_or(radius / disc.radius);
                        let mut position = camera.point(disc.centre).map(|v| v * factor);
                        viewer.surface_seed.set(seed);
                        // The object's `+0xa0` words: global 2 >> 14 picks the ring
                        // (model 134 calls child 314 only when it is non-zero; Saturn's
                        // seed low word 0xffa1 gives 3). The old test input left it 0,
                        // so no planet ever drew a ring.
                        let mut inputs = AnimationInputs::test(0);
                        inputs.globals[2] = seed as u16;
                        inputs.globals[3] = (seed >> 16) as u16;
                        // F1680's instance +0x130 is the descriptor scale offset, which
                        // F1750 subtracts from the ring child's scale. With 0 the child
                        // shifted by 31 and its geometry overflowed.
                        let key_scale = viewer.model_scale_offset(model).unwrap_or(0);
                        let light = camera.direction(light);
                        // The view space is 32-bit: a distant planet is drawn through a
                        // matrix shrunk by a power of two (the position shrinks with it),
                        // which leaves the picture as it was.
                        let reach = position.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
                        // The terrain's 32-bit arithmetic keeps the planet's radius and distance well
                        // inside the range the original runs it in (radii of 2^20 to 2^26).
                        let radial_terrain = self.capture
                            && !disc.star
                            && crate::modern_world::Kind::from_model(model).heading_stable();
                        let (radius_limit, minimum_scale) = if radial_terrain {
                            (67_108_864.0, 0.125)
                        } else {
                            (16_777_216.0, 1.0)
                        };
                        let shrink = (reach / 1.0e9)
                            .max(radius / radius_limit)
                            .max(minimum_scale)
                            .log2()
                            .ceil()
                            .min(16.0);
                        let shrunk = 0.5_f64.powf(shrink);
                        position = position.map(|v| v * shrunk);
                        let rows = disc
                            .orientation
                            .map(|axis| camera.direction(axis).map(|v| v * shrunk));
                        // Modern: the terrain is subdivided in the planet's own frame, so
                        // turning the view cannot re-round the ground (it jittered by tenths
                        // of a metre per frame, worst looking down near the surface).
                        let distance_squared = position.iter().map(|v| v * v).sum::<f64>();
                        let view_radius = radius * shrunk;
                        let indexed_giant =
                            self.capture && ringed_giant && distance_squared > view_radius.powi(2);
                        // Use the same indexed relief cover from the pad to orbit.
                        let indexed_surface = self.terrain_streamer.is_some()
                            && self.capture
                            && !disc.star
                            && (118..=133).contains(&model);
                        let indexed_orbit = indexed_surface
                            && (self.showcase
                                || distance(camera.position, disc.centre) * factor > radius * 1.2);
                        if indexed_orbit {
                            let [x, y, z] = position;
                            let bound = view_radius * 1.2;
                            if z + bound <= 0.0
                                || x.abs() * 1.6 > z + 1.9 * bound
                                || y.abs() * 2.0 > z + 2.3 * bound
                            {
                                continue;
                            }
                        }
                        // The real Earth is drawn as its mapped globe from afar: the
                        // streamed tiles are too coarse up there to hold its coasts.
                        let real_globe_range = ffe_core::earth::applies(seed)
                            && distance(camera.position, disc.centre) * factor > radius * 1.12;
                        let terrain = if terrain_candidates.contains(&(model, seed))
                            && !real_globe_range
                            && !self.globe_only
                        {
                            let pose = Self::terrain_pose(disc, camera, factor * shrunk);
                            let approach = self
                                .terrain_approach
                                .and_then(|(m, s, eye)| (m == model && s == seed).then_some(eye));
                            pose.and_then(|pose| {
                                self.terrain_streamer.as_mut()?.select(
                                    &pose,
                                    self.terrain_view_width as f64 * 0.8,
                                    2.0,
                                    approach,
                                )
                            })
                        } else {
                            None
                        };
                        let indexed = indexed_giant || indexed_surface;
                        viewer.set_surface_frame((radial_terrain && !indexed).then(|| {
                            let mean_length = disc
                                .orientation
                                .iter()
                                .map(|axis| axis.iter().map(|v| v * v).sum::<f64>().sqrt())
                                .sum::<f64>()
                                / 3.0;
                            (position, shrunk * mean_length)
                        }));
                        let rendered = if indexed {
                            viewer.render_body_layers(
                                model, rows, position, light, &inputs, key_scale,
                            )
                        } else {
                            viewer.render_scene_with_instance(
                                model, rows, position, light, &inputs, key_scale,
                            )
                        };
                        viewer.set_surface_frame(None);
                        if let Ok(frame) = rendered {
                            if indexed {
                                let axes = disc.orientation.map(|axis| camera.direction(axis));
                                let first_shell = self.atmospheres.len();
                                self.draw_indexed_body_layers(
                                    viewer, &frame, model, axes, position,
                                );
                                let batch = self.batches.len() - 1;
                                if !indexed_giant && primary.is_some() {
                                    self.capture_ground_basis(batch, disc, camera, factor * shrunk);
                                    self.capture_world_atmospheres(
                                        first_shell,
                                        disc,
                                        camera,
                                        factor * shrunk,
                                    );
                                }
                                if let Some((meshes, rivers)) = terrain {
                                    self.terrain_meshes.push((batch, meshes));
                                    if !rivers.is_empty() {
                                        self.terrain_rivers.push((batch, rivers));
                                    }
                                } else if indexed_giant || indexed_orbit {
                                    // A local view keeps streamed relief, even when the
                                    // terrain is outside the current view. The orbital
                                    // sphere would erase hills and can cover the sky.
                                    self.orbital_bodies.push((
                                        batch,
                                        crate::modern_terrain::OrbitalBody {
                                            centre: position,
                                            radius: view_radius,
                                            rows: axes,
                                            light: light.map(|v| -v as f32),
                                            colour: match model {
                                                134 => [191, 136, 110],
                                                135 => [123, 161, 201],
                                                136 => [206, 182, 120],
                                                137 => [153, 113, 87],
                                                _ => self.disc_colour(disc),
                                            },
                                            seed,
                                            ring_axes: frame
                                                .render_children
                                                .iter()
                                                .find(|child| child.model == 314)
                                                .map(|child| {
                                                    [0, 6].map(|start| {
                                                        let axis = std::array::from_fn(|k| {
                                                            f64::from(child.matrix[start + k])
                                                        });
                                                        let length = axis
                                                            .iter()
                                                            .map(|v| v * v)
                                                            .sum::<f64>()
                                                            .sqrt()
                                                            .max(1.0);
                                                        axis.map(|v| v / length)
                                                    })
                                                }),
                                        },
                                    ));
                                }
                                continue;
                            }
                            let first_shell = self.atmospheres.len();
                            let first_batch = self.batches.len();
                            let surface = frame.surface_poses.first().filter(|pose| {
                                self.capture
                                    && pose.model == model
                                    && frame.solids.iter().enumerate().all(|(index, solid)| {
                                        solid.as_ref().is_none_or(|solid| solid.views.is_empty())
                                            || frame.surface_faces.get(index) == Some(&Some(0))
                                    })
                            });
                            if let Some(pose) = surface {
                                self.draw_surface_frame(viewer, &frame, pose);
                            } else {
                                self.draw_frame(viewer, &frame);
                            }
                            if primary.is_some() && !disc.star {
                                if distance_squared < (view_radius * 1.2).powi(2) {
                                    self.capture_ground_basis(
                                        first_batch,
                                        disc,
                                        camera,
                                        factor * shrunk,
                                    );
                                }
                                self.capture_world_atmospheres(
                                    first_shell,
                                    disc,
                                    camera,
                                    factor * shrunk,
                                );
                            }
                            continue;
                        }
                    }
                }
            }
            // The distant sphere and Classic disc are exterior views.
            if z <= 0.0 || z <= disc.radius.max(2.0) {
                continue;
            }
            let ahead = camera.point(disc.centre);
            if self.capture && !disc.star {
                self.draw_modern_planet_disc(disc, ahead, camera, light);
                continue;
            }
            let [cx, cy, _] = ahead;
            let scale = 256.0 / z;
            let radius = disc.radius * scale;
            if radius < 0.6 {
                self.pixel(
                    (160.0 + cx * scale) as i32,
                    (79.0 - cy * scale) as i32,
                    disc.colours.0,
                );
                continue;
            }
            let light = camera.direction(light);
            let (x0, y0) = (160.0 + cx * scale, 79.0 - cy * scale);
            let top = (y0 - radius).floor().max(0.0) as i32;
            let bottom = (y0 + radius).ceil().min(157.0) as i32;
            for y in top..=bottom {
                let dy = (f64::from(y) + 0.5 - y0) / radius;
                if dy.abs() > 1.0 {
                    continue;
                }
                let half = (1.0 - dy * dy).sqrt() * radius;
                let left = (x0 - half).round().max(0.0) as i32;
                let right = (x0 + half).round().min(319.0) as i32;
                for x in left..=right {
                    let dx = (f64::from(x) + 0.5 - x0) / radius;
                    let depth = (1.0 - dx * dx - dy * dy).max(0.0).sqrt();
                    // The sphere normal in view space (y is up on screen).
                    let lit = dx * light[0] - dy * light[1] + depth * light[2];
                    let colour = if disc.star || lit > 0.0 {
                        disc.colours.0
                    } else {
                        disc.colours.1
                    };
                    self.pixel(x, y, colour);
                }
            }
        }
    }
}

/// A flat shape of a ship's undercarriage (models 186 and 187) with no face in
/// space: Modern would paint it at the original's resolution, as grey discs beside
/// the wheels FFED3D's ship meshes carry themselves.
fn old_wheel(frame: &Frame, index: usize) -> bool {
    frame.solids.get(index).is_none_or(Option::is_none)
        && frame
            .shape_owners
            .get(index)
            .and_then(|owner| frame.render_children.get(owner.checked_sub(1)?))
            .is_some_and(|child| matches!(child.model, 186 | 187))
}
