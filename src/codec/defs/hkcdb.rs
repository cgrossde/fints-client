//! HKCDB, SEPA-Dauerauftragsbestand anfordern. Messages 2022, C.10.2.3.4.

use super::common::Kti1;
use super::hkips::SupportedPainMessages1;
use crate::codec::{An, Num, Segment};

/// HKCDB version 1, customer order. Messages 2022, C.10.2.3.4.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  Unterstützte SEPA pain messages DEG          M     1
///  4  Auftragsidentifikation     DE   an    ..99   O     1
///  5  Maximale Anzahl Einträge   DE   num   ..4    C     1
///  6  Aufsetzpunkt               DE   an    ..35   C     1
/// ```
///
/// Without an order ID the bank lists every standing order of the account.
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCDB", version = 1)]
pub struct HkCdb1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 Unterstützte SEPA pain messages (formats the client reads).
    pub formats: SupportedPainMessages1,
    /// 4 Auftragsidentifikation: one order instead of all.
    #[de(max = 99)]
    pub order_id: Option<An>,
    /// 5 Maximale Anzahl Einträge (O when HICDBS allows it).
    #[de(max = 4)]
    pub max_entries: Option<Num>,
    /// 6 Aufsetzpunkt (M after the bank sent one).
    #[de(max = 35)]
    pub touchdown: Option<An>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCDB:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09:urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.03'",
    "HKCDB:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03+++4711-2'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCdb1 = round_trip(SAMPLES[0]);
        assert_eq!(v.formats.descriptors.len(), 2);
        assert!(v.order_id.is_none() && v.touchdown.is_none());
        let v: HkCdb1 = round_trip(SAMPLES[1]);
        assert_eq!(v.touchdown.as_ref().map(An::as_str), Some("4711-2"));
    }
}
