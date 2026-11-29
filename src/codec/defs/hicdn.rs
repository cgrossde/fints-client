//! HICDN, SEPA-Dauerauftrag ändern bestätigen. Messages 2022, C.10.2.3.2.

use crate::codec::{An, Segment};

/// HICDN version 1, bank answer to HKCDN 1. Messages 2022, C.10.2.3.2.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Auftragsidentifikation     DE   an    ..99   M     1
///  3  Auftragsidentifikation alt DE   an    ..99   O     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDN", version = 1)]
pub struct HiCdn1 {
    /// 2 Auftragsidentifikation (a new one when the bank assigned one).
    #[de(max = 99)]
    pub order_id: An,
    /// 3 Auftragsidentifikation alt.
    #[de(max = 99)]
    pub previous_order_id: Option<An>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICDN:4:1:3+DA0002+DA0001'", "HICDN:4:1:3+DA0001'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HiCdn1 = round_trip(SAMPLES[0]);
        assert_eq!(v.previous_order_id.as_ref().map(An::as_str), Some("DA0001"));
        let v: HiCdn1 = round_trip(SAMPLES[1]);
        assert!(v.previous_order_id.is_none());
    }
}
