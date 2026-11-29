//! HICDBS, SEPA-Dauerauftragsbestand Parameter. Messages 2022, C.10.2.3.4
//! and the data dictionary.

use crate::codec::{Code, DataElementGroup, Jn, Num, Segment};

/// Parameter SEPA-Dauerauftragsbestand, version 1. Messages 2022, data
/// dictionary.
///
/// ```text
/// Nr. Name                        Typ  Format Länge Status Anzahl
///  1  Eingabe Anzahl Einträge erlaubt DE jn   1     M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct StandingOrderListParameters1 {
    /// 1 Eingabe Anzahl Einträge erlaubt.
    pub max_entries_allowed: Jn,
}

/// HICDBS version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter SEPA-Dauerauftragsbestand DEG        M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDBS", version = 1)]
pub struct HiCdbs1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter SEPA-Dauerauftragsbestand.
    pub parameters: StandingOrderListParameters1,
}

/// From the BPD of the recorded traces (DKB, comdirect).
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICDBS:19:1:3+1+1+0+N'", "HICDBS:34:1:4+999+1+0+N'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let v: HiCdbs1 = round_trip(SAMPLES[0]);
        assert_eq!(v.parameters.max_entries_allowed, Jn::NO);
        let v: HiCdbs1 = round_trip(SAMPLES[1]);
        assert_eq!(v.max_orders, Num::new(999));
    }
}
