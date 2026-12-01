//! Two bulletin-board conversations: F457/F458's donations (0x982c/0x982d)
//! and F518/F519's commodity sale (0x982a).

/// F457's six offers, in tenths ($0.1 to $10000), each a 0x986e row.
pub const DONATIONS: [u32; 6] = [1, 10, 100, 1000, 10_000, 100_000];
/// 0x983f "Hang up.".
pub const HANG_UP: u16 = 0x983f;

/// F458: give `amount` (tenths) from `cash`, adjusting `reputation`
/// (`DATA_008922`). Returns the page: 0x9950 when the cash is short (F440
/// puts it back), 0x99e1 for $10000 or more, else 0x99e0. A gift of $100 or
/// more raises the reputation by one; $1000 or more, or any reputation above
/// five, sets it to five.
pub fn donate(amount: u32, cash: &mut u32, reputation: &mut i32) -> u16 {
    if amount > *cash {
        return 0x9950;
    }
    *cash -= amount;
    if amount >= 0x3e8 {
        *reputation = reputation.saturating_add(1);
    }
    if amount >= 0x2710 || *reputation > 5 {
        *reputation = 5;
    }
    if amount >= 0x186a0 {
        0x99e1
    } else {
        0x99e0
    }
}

/// F519: sell one tonne of `good` to the advertiser for `price` (tenths).
/// `false` when there is none aboard (0x98e5).
pub fn sell_tonne(good: usize, price: u32, hold: &mut [u16], cash: &mut u32) -> bool {
    match hold.get_mut(good) {
        Some(tonnes) if *tonnes > 0 => {
            *tonnes -= 1;
            *cash = cash.saturating_add(price);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f458_raises_reputation_and_caps_it_at_five() {
        let mut cash = 1_000_000;
        let mut reputation = 0;
        assert_eq!(donate(10, &mut cash, &mut reputation), 0x99e0);
        assert_eq!(reputation, 0);
        assert_eq!(donate(1_000, &mut cash, &mut reputation), 0x99e0);
        assert_eq!(reputation, 1);
        assert_eq!(donate(10_000, &mut cash, &mut reputation), 0x99e0);
        assert_eq!(reputation, 5);
        assert_eq!(donate(100_000, &mut cash, &mut reputation), 0x99e1);
        assert_eq!(cash, 1_000_000 - 111_010);
        let mut poor = 5;
        assert_eq!(donate(10, &mut poor, &mut reputation), 0x9950);
        assert_eq!(poor, 5);
        let mut negative = -3;
        donate(1_000, &mut cash, &mut negative);
        assert_eq!(negative, -2);
    }

    #[test]
    fn f519_sells_one_tonne_at_the_advertised_price() {
        let mut hold = vec![0u16; 4];
        hold[2] = 3;
        let mut cash = 100;
        assert!(sell_tonne(2, 250, &mut hold, &mut cash));
        assert_eq!((hold[2], cash), (2, 350));
        assert!(!sell_tonne(1, 250, &mut hold, &mut cash));
    }
}
