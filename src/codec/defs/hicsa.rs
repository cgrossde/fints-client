//! HICSA, Terminierte SEPA-Überweisung ändern bestätigen. Messages 2022,
//! C.10.2.2.2.

use crate::codec::{An, Segment};

/// HICSA version 1, bank answer to HKCSA 1. Messages 2022, C.10.2.2.2.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Auftragsidentifikation     DE   an    ..99   M     1
///  3  Auftragsidentifikation alt DE   an    ..99   O     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICSA", version = 1)]
pub struct HiCsa1 {
    /// 2 Auftragsidentifikation.
    #[de(max = 99)]
    pub order_id: An,
    /// 3 Auftragsidentifikation alt.
    #[de(max = 99)]
    pub previous_order_id: Option<An>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICSA:4:1:3+TU0002+TU0001'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HiCsa1 = round_trip(SAMPLES[0]);
        assert_eq!(v.order_id.as_str(), "TU0002");
    }
}
