//! HKCSL, Terminierte SEPA-Überweisung löschen. Messages 2022, C.10.2.2.4.

use super::common::Kti1;
use crate::codec::{An, Bin, Segment};

/// HKCSL version 1, customer order. Messages 2022, C.10.2.2.4.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  C     1
///  4  SEPA pain message          DE   bin    ..    C     1
///  5  Auftragsidentifikation     DE   an    ..99   M     1
/// ```
///
/// Descriptor and message are mandatory when HICSLS says "Senden der
/// Auftragsdaten erforderlich".
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCSL", version = 1)]
pub struct HkCsl1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: Option<An>,
    /// 4 SEPA pain message.
    pub message: Option<Bin>,
    /// 5 Auftragsidentifikation.
    #[de(max = 99)]
    pub order_id: An,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCSL:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03+@11@<Document/>+TU0001'",
    "HKCSL:3:1+DE00120300009900012345:BYLADEM1001+++TU0001'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCsl1 = round_trip(SAMPLES[0]);
        assert!(v.message.is_some());
        let v: HkCsl1 = round_trip(SAMPLES[1]);
        assert!(v.descriptor.is_none() && v.message.is_none());
        assert_eq!(v.order_id.as_str(), "TU0001");
    }
}
