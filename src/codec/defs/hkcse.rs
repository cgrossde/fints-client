//! HKCSE, Terminierte SEPA-Überweisung einreichen. Messages 2022,
//! C.10.2.2.1.

use super::common::Kti1;
use crate::codec::{An, Bin, Segment};

/// HKCSE version 1, customer order. Messages 2022, C.10.2.2.1.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  M     1
///  4  SEPA pain message          DE   bin    ..    M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCSE", version = 1)]
pub struct HkCse1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: An,
    /// 4 SEPA pain message.
    pub message: Bin,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCSE:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09+@11@<Document/>'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCse1 = round_trip(SAMPLES[0]);
        assert_eq!(v.message.0, b"<Document/>");
    }
}
