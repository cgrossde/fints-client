//! HKCDE, SEPA-Dauerauftrag einrichten. Messages 2022, C.10.2.3.1.

use super::common::Kti1;
use super::hicdb::StandingOrderDetails3;
use crate::codec::{An, Bin, Segment};

/// HKCDE version 1, customer order. Messages 2022, C.10.2.3.1.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  M     1
///  4  SEPA pain message          DE   bin    ..    M     1
///  5  Dauerauftragdetails        DEG               M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCDE", version = 1)]
pub struct HkCde1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: An,
    /// 4 SEPA pain message.
    pub message: Bin,
    /// 5 Dauerauftragdetails.
    pub details: StandingOrderDetails3,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCDE:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09+@11@<Document/>+20270115:M:1:15'",
    "HKCDE:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09+@11@<Document/>+20270118:W:2:1:20271227'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCde1 = round_trip(SAMPLES[0]);
        assert_eq!(v.message.0, b"<Document/>");
        assert!(v.details.last.is_none());
        let v: HkCde1 = round_trip(SAMPLES[1]);
        assert_eq!(v.details.unit.as_str(), "W");
        assert!(v.details.last.is_some());
    }
}
