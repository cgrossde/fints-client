//! HKCSA, Terminierte SEPA-Überweisung ändern. Messages 2022, C.10.2.2.2.

use super::common::Kti1;
use crate::codec::{An, Bin, Segment};

/// HKCSA version 1, customer order. Messages 2022, C.10.2.2.2.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  M     1
///  4  SEPA pain message          DE   bin    ..    M     1
///  5  Auftragsidentifikation     DE   an    ..99   M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCSA", version = 1)]
pub struct HkCsa1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: An,
    /// 4 SEPA pain message.
    pub message: Bin,
    /// 5 Auftragsidentifikation.
    #[de(max = 99)]
    pub order_id: An,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCSA:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03+@11@<Document/>+TU0001'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCsa1 = round_trip(SAMPLES[0]);
        assert_eq!(v.order_id.as_str(), "TU0001");
    }
}
