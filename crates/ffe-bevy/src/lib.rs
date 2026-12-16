//! Throwaway Bevy spike for the Bevy migration plan's Phase 0 build proof.
//!
//! Bevy is embedded as a renderer on the wgpu device that `ffe-render` already
//! owns: the app is built by hand and stepped with [`App::update`]. There is no
//! window, no `bevy_winit`, no `App::run` and no pipelined rendering here, and
//! nothing is wired into the game yet.

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use bevy::render::renderer::{
    RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue,
};
use bevy::render::settings::RenderCreation;
use bevy::render::RenderPlugin;

/// Build the embedded Bevy app on top of an existing `ffe-render` renderer.
///
/// Bevy joins the renderer's instance, adapter, device and queue instead of
/// opening its own. The app is fully set up but never run: call
/// [`App::update`] once per Modern frame.
pub fn build_app(renderer: &ffe_render::Renderer) -> App {
    let adapter_info = renderer.adapter_handle().get_info();
    let render_creation = RenderCreation::manual(
        RenderDevice::from(renderer.device().clone()),
        RenderQueue::new(renderer.queue().clone()),
        RenderAdapterInfo::new(adapter_info),
        RenderAdapter::new(renderer.adapter_handle().clone()),
        RenderInstance::new(renderer.instance().clone()),
    );

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .build()
            // No runner: the game's own loop steps the app with `update`.
            .disable::<ScheduleRunnerPlugin>()
            .set(RenderPlugin {
                render_creation,
                ..default()
            }),
    );
    // `PipelinedRenderingPlugin` is never added: it needs the `multi_threaded`
    // feature, which this crate leaves off so `update` submits this frame's work.
    app.add_plugins(PresentSpikePlugin);
    app.finish();
    app.cleanup();
    app
}

/// A minimal plugin that clears the picture to a colour.
pub struct PresentSpikePlugin;

impl Plugin for PresentSpikePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, clear_to_colour);
    }
}

fn clear_to_colour(mut clear: ResMut<ClearColor>) {
    clear.0 = Color::srgb(0.05, 0.05, 0.10);
}
