//! HICSE, Einreichung terminierter SEPA-Überweisung bestätigen. Messages
//! 2022, C.10.2.2.1.

use crate::codec::{An, Segment};

/// HICSE version 1, bank answer to HKCSE 1. Messages 2022, C.10.2.2.1.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Auftragsidentifikation     DE   an    ..99   O     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICSE", version = 1)]
pub struct HiCse1 {
    /// 2 Auftragsidentifikation; absent when the bank cannot name it yet.
    #[de(max = 99)]
    pub order_id: Option<An>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICSE:4:1:3+TU0002'", "HICSE:4:1:3'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HiCse1 = round_trip(SAMPLES[0]);
        assert_eq!(v.order_id.as_ref().map(An::as_str), Some("TU0002"));
        let v: HiCse1 = round_trip(SAMPLES[1]);
        assert_eq!(v.order_id, None);
    }
}
