//! The doors of the docking lift in FFED3D's art, fitted to the lift scene.

use ffe_convert::xfile::Model;

/// The station's entrance tunnel, the lift cage and the lift's inner door.
pub(crate) const ENTRANCE: u32 = 227;
pub(crate) const CAGE: u32 = 234;
pub(crate) const INNER_DOOR: u32 = 236;

/// The mesh a lift scene draws in place of `mesh`, or `None` to draw it as it is.
///
/// The entrance tunnel is an airlock: its inner door shuts as its outer one opens. In the
/// lift that inner door stands between the ship and the lift, so it came down in front of
/// the cockpit as the way opened. It is left out; the cage has a door at the same place.
pub(crate) fn lift_mesh(model: u32, mesh: &Model) -> Option<Model> {
    if model != ENTRANCE {
        return None;
    }
    let (open, shut) = (mesh.door_pose(0.0), mesh.door_pose(1.0));
    let mut changed = mesh.clone();
    changed.triangles.retain(|triangle| {
        let moves = open.corners(triangle).0 != shut.corners(triangle).0;
        let inner = triangle.positions.iter().map(|p| p[2]).sum::<f32>() < 0.0;
        !(moves && inner)
    });
    Some(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Local only: `FFED3D_DIR=<art> cargo test -p ffe-rs --lib
    /// an_open_lift_door_clears_the_doorway -- --ignored`.
    #[test]
    #[ignore = "Local-only: needs the FFED3D art (FFED3D_DIR)"]
    fn an_open_lift_door_clears_the_doorway() {
        let art = std::path::PathBuf::from(std::env::var_os("FFED3D_DIR").unwrap());
        // Each part's fraction through its clip when the original's door word is open.
        for (model, open) in [(ENTRANCE, 0.0), (CAGE, 0.5), (INNER_DOOR, 0.0)] {
            let bytes = std::fs::read(art.join(format!("MODELS/{model}/model.X"))).unwrap();
            let mesh = ffe_convert::xfile::read(&bytes).unwrap();
            let mesh = lift_mesh(model, &mesh).unwrap_or(mesh);
            let (pose, shut) = (
                mesh.door_pose(open),
                mesh.door_pose(if model == CAGE { 0.0 } else { 1.0 }),
            );
            let mut doors = 0;
            for triangle in &mesh.triangles {
                let corners = pose.corners(triangle).0;
                if corners == shut.corners(triangle).0 {
                    continue;
                }
                doors += 1;
                // The doorway reaches 2.46 art units (24,600) above the middle.
                assert!(
                    corners.iter().all(|p| p[1] > 2.3),
                    "model {model} has a door across the open doorway: {corners:?}"
                );
            }
            assert!(doors > 0, "model {model} keeps a moving door");
        }
    }
}
