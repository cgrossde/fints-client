//! HICSBS, Bestand terminierter SEPA-Überweisungen Parameter. Messages
//! 2022, C.10.2.2.3.1 and the data dictionary.

use crate::codec::{Code, DataElementGroup, Jn, Num, Segment};

/// Parameter Bestand terminierter SEPA-Überweisungen, version 1. Messages
/// 2022, data dictionary.
///
/// ```text
/// Nr. Name                        Typ  Format Länge Status Anzahl
///  1  Eingabe Anzahl Einträge erlaubt DE jn   #     M     1
///  2  Zeitraum möglich            DE   jn     #     M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct ScheduledListParameters1 {
    /// 1 Eingabe Anzahl Einträge erlaubt.
    pub max_entries_allowed: Jn,
    /// 2 Zeitraum möglich.
    pub period_allowed: Jn,
}

/// HICSBS version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter Bestand terminierter SEPA-Überweisungen DEG M 1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICSBS", version = 1)]
pub struct HiCsbs1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter Bestand terminierter SEPA-Überweisungen.
    pub parameters: ScheduledListParameters1,
}

/// From the BPD of the recorded traces (DKB, comdirect).
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICSBS:27:1:3+1+1+0+N:N'", "HICSBS:31:1:4+999+1+0+N:N'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let p = round_trip::<HiCsbs1>(SAMPLES[0]).parameters;
        assert_eq!((p.max_entries_allowed, p.period_allowed), (Jn::NO, Jn::NO));
        round_trip::<HiCsbs1>(SAMPLES[1]);
    }
}
