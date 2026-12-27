//! HICDE, SEPA-Dauerauftragseinrichtung bestätigen. Messages 2022,
//! C.10.2.3.1.

use crate::codec::{An, Segment};

/// HICDE version 1, bank answer to HKCDE 1. Messages 2022, C.10.2.3.1.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Auftragsidentifikation     DE   an    ..99   O     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDE", version = 1)]
pub struct HiCde1 {
    /// 2 Auftragsidentifikation; absent when the bank cannot name it yet.
    #[de(max = 99)]
    pub order_id: Option<An>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICDE:4:1:3+DA0002'", "HICDE:4:1:3'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HiCde1 = round_trip(SAMPLES[0]);
        assert_eq!(v.order_id.as_ref().map(An::as_str), Some("DA0002"));
        let v: HiCde1 = round_trip(SAMPLES[1]);
        assert_eq!(v.order_id, None);
    }
}
