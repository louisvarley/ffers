//! `enhancement-19`: the market screen's trend arrows and averages.

use super::*;

impl Screen {
    /// `enhancement-19`: an arrow after each price (down: below the galactic average, up:
    /// above it, a dash within [`crate::trade::TREND_BAND`]), and the average and how far this
    /// market is from it above the cargo block, for the row under the pointer (the selected
    /// row when it is over none).
    pub(super) fn draw_market_averages(&mut self, view: &MarketView, first: usize) {
        let pitch = station::layout(StationScreen::Market).pitch;
        let mut y = station::LIST_TOP;
        for row in view.rows.iter().skip(first) {
            if y + pitch >= station::LIST_BOTTOM {
                break;
            }
            if let Some(average) = row.average {
                let price = format!("${}", crate::trade::credits(row.price));
                let x = station::MARKET_PRICE_X + self.font.width(&price).unwrap_or(0) as i32 + 2;
                if x + 5 < station::MARKET_STOCK_X {
                    self.draw_trend(x, y + 1, crate::trade::trend(row.price, average));
                }
            }
            y += pitch;
        }
        if let Some((row, average)) = view
            .rows
            .get(view.readout_row())
            .and_then(|row| Some((row, row.average?)))
        {
            self.text(station::STATUS_LABEL_X as usize, 118, "Galactic avg", 0x43);
            let line = format!(
                "${}  {}",
                crate::trade::credits(average),
                crate::trade::percent_text(row.price, average)
            );
            self.text(station::STATUS_LABEL_X as usize, 128, &line, 0x0f);
        }
    }
}
