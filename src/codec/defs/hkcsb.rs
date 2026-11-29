//! HKCSB, Bestand terminierter SEPA-Überweisungen anfordern. Messages
//! 2022, C.10.2.2.3.1.

use super::common::Kti1;
use super::hkips::SupportedPainMessages1;
use crate::codec::{An, Dat, Num, Segment};

/// HKCSB version 1, customer order. Messages 2022, C.10.2.2.3.1.
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  Unterstützte SEPA pain messages DEG          M     1
///  4  Von Datum                  DE   dat    #     C     1
///  5  Bis Datum                  DE   dat    #     C     1
///  6  Maximale Anzahl Einträge   DE   num   ..4    C     1
///  7  Aufsetzpunkt               DE   an    ..35   C     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HKCSB", version = 1)]
pub struct HkCsb1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 Unterstützte SEPA pain messages.
    pub formats: SupportedPainMessages1,
    /// 4 Von Datum (O when HICSBS "Zeitraum möglich").
    pub from: Option<Dat>,
    /// 5 Bis Datum.
    pub to: Option<Dat>,
    /// 6 Maximale Anzahl Einträge.
    #[de(max = 4)]
    pub max_entries: Option<Num>,
    /// 7 Aufsetzpunkt.
    #[de(max = 35)]
    pub touchdown: Option<An>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HKCSB:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03'",
    "HKCSB:3:1+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09+20270101+20271231++4711-2'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HkCsb1 = round_trip(SAMPLES[0]);
        assert!(v.from.is_none() && v.touchdown.is_none());
        let v: HkCsb1 = round_trip(SAMPLES[1]);
        assert!(v.from.is_some() && v.to.is_some() && v.max_entries.is_none());
        assert_eq!(v.touchdown.as_ref().map(An::as_str), Some("4711-2"));
    }
}
