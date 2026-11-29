//! HICSB, Bestand terminierter SEPA-Überweisungen rückmelden. Messages
//! 2022, C.10.2.2.3.1.

use super::common::Kti1;
use crate::codec::{An, Bin, Jn, Segment};

/// HICSB version 1, one scheduled transfer per segment. Messages 2022,
/// C.10.2.2.3.1.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  M     1
///  4  SEPA pain message          DE   bin    ..    M     1
///  5  Auftragsidentifikation     DE   an    ..99   C     1
///  6  Auftrag löschbar           DE   jn     #     O     1
///  7  Auftrag änderbar           DE   jn     #     O     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICSB", version = 1)]
pub struct HiCsb1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: An,
    /// 4 SEPA pain message.
    pub message: Bin,
    /// 5 Auftragsidentifikation.
    #[de(max = 99)]
    pub order_id: Option<An>,
    /// 6 Auftrag löschbar.
    pub deletable: Option<Jn>,
    /// 7 Auftrag änderbar.
    pub changeable: Option<Jn>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HICSB:4:1:3+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03+@11@<Document/>+TU0001+J+N'",
    "HICSB:4:1:3+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03+@11@<Document/>'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HiCsb1 = round_trip(SAMPLES[0]);
        assert_eq!(v.order_id.as_ref().map(An::as_str), Some("TU0001"));
        assert_eq!((v.deletable, v.changeable), (Some(Jn::YES), Some(Jn::NO)));
        let v: HiCsb1 = round_trip(SAMPLES[1]);
        assert!(v.order_id.is_none() && v.deletable.is_none());
    }
}
