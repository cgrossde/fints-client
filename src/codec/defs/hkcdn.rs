//! HKCDN, SEPA-Dauerauftrag ändern. Messages 2022, C.10.2.3.2.

use super::common::Kti1;
use super::hicdb::StandingOrderDetails3;
use crate::codec::{An, Bin, Dat, Segment};

/// HKCDN version 1, customer order. Messages 2022, C.10.2.3.2.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  M     1
///  4  SEPA pain message          DE   bin    ..    M     1
///  5  Ausführungsdatum           DE   dat    #     C     1
///  6  Auftragsidentifikation     DE   an    ..99   C     1
///  7  Dauerauftragdetails        DEG               C     1
/// ```
///
/// Field 5 is the date of a scheduled change (only when HICDNS allows
/// scheduled changes); the order ID is mandatory when the bank gave one.
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCDN", version = 1)]
pub struct HkCdn1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: An,
    /// 4 SEPA pain message.
    pub message: Bin,
    /// 5 Ausführungsdatum (of a scheduled change).
    pub execution_date: Option<Dat>,
    /// 6 Auftragsidentifikation.
    #[de(max = 99)]
    pub order_id: Option<An>,
    /// 7 Dauerauftragdetails.
    pub details: Option<StandingOrderDetails3>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCDN:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09+@11@<Document/>++DA0001+20270101:M:1:1'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCdn1 = round_trip(SAMPLES[0]);
        assert!(v.execution_date.is_none());
        assert_eq!(v.order_id.as_ref().map(An::as_str), Some("DA0001"));
        assert!(v.details.is_some_and(|d| d.last.is_none()));
    }
}
