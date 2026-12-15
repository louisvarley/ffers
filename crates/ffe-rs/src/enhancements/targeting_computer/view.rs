//! `enhancement-10`: drawing the ship list and its button.

use super::*;

impl Screen {
    /// The Combat Targeting Computer's list, drawn as the navigation computer's
    /// places list is (`draw_places`): marker bitmap 0x31 and a name fifteen
    /// pixels to its right, nine rows in each of two columns, over the flight
    /// view with no panel behind it. The name is in the ship's status colour
    /// (red hostile, blue police, green otherwise); the ship the player picked
    /// has a red square for its marker.
    pub(super) fn draw_npc_list(&mut self) {
        // The glass dashboard projects the list itself
        // (`glass_dash::projection`), in the same style as the services pages.
        if self
            .glass_data
            .as_ref()
            .is_some_and(|data| data.ships.is_some())
        {
            return;
        }
        use crate::enhancements::targeting_computer::{list_cell, row_label, LIST_ROWS};
        let rows = self.combat_labels.clone();
        if rows.is_empty() {
            self.text(10, 5, "No ships in range.", 0x11);
        }
        for (index, label) in rows.iter().take(LIST_ROWS).enumerate() {
            let Some((x, y)) = list_cell(index) else {
                break;
            };
            if self.npc_list_selected == Some(label.ship) {
                self.rect(x as usize, y as usize, 10, 10, targeter::COMBAT_COLOUR);
            } else if let Some(marker) = &self.marker {
                marker.blit_colours(&mut self.frame, &self.palette, x, y);
            }
            let text = row_label(label, index).to_ascii_uppercase();
            self.text((x + 15) as usize, y as usize, &text, label.colour.palette());
        }
    }

    /// `enhancement-10`: the port-only NPC targeting button, drawn from the
    /// embedded PNG over the last rows of the flight view.
    pub(super) fn draw_npc_button(&mut self) {
        // Pressed while the list is open.
        let icon = if self.npc_list_open {
            self.npc_icon_pressed
                .clone()
                .or_else(|| self.npc_icon.clone())
        } else {
            self.npc_icon.clone()
        };
        let Some(icon) = icon else {
            return;
        };
        let (origin_x, origin_y, _, _) = crate::enhancements::targeting_computer::NPC_BUTTON;
        for y in 0..icon.height {
            for x in 0..icon.width {
                let [red, green, blue, alpha] = icon.pixels[(y * icon.width + x) as usize];
                if alpha == 0 {
                    continue;
                }
                let (px, py) = (origin_x + x as i32, origin_y + y as i32);
                if !(0..320).contains(&px) || !(0..200).contains(&py) {
                    continue;
                }
                let index = py as usize * 320 + px as usize;
                let dst = self.frame[index];
                let blend = |source: u8, channel: u32| {
                    (u32::from(source) * u32::from(alpha)
                        + ((dst >> channel) & 0xff) * (255 - u32::from(alpha)))
                        / 255
                };
                self.frame[index] = blend(red, 16) << 16 | blend(green, 8) << 8 | blend(blue, 0);
            }
        }
    }
}
