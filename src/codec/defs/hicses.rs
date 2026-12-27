//! HICSES, Terminierte SEPA-Überweisung einreichen Parameter. Messages 2022,
//! C.10.2.2.1 and the data dictionary.

use crate::codec::{Code, DataElementGroup, Num, Segment};

/// Parameter terminierte SEPA-Überweisung einreichen, version 1. Messages
/// 2022, data dictionary.
///
/// ```text
/// Nr. Name                  Typ  Format Länge Status Anzahl
///  1  Minimale Vorlaufzeit  DE   num    ..4   M     1
///  2  Maximale Vorlaufzeit  DE   num    ..4   M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct ScheduledCreateParameters1 {
    /// 1 Minimale Vorlaufzeit (days).
    #[de(max = 4)]
    pub min_lead: Num,
    /// 2 Maximale Vorlaufzeit (days).
    #[de(max = 4)]
    pub max_lead: Num,
}

/// HICSES version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter terminierte SEPA-Überweisung einreichen DEG M 1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICSES", version = 1)]
pub struct HiCses1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter terminierte SEPA-Überweisung einreichen.
    pub parameters: ScheduledCreateParameters1,
}

/// From the BPD of the recorded traces (DKB, comdirect).
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICSES:28:1:3+1+1+0+1:360'", "HICSES:29:1:4+999+1+0+1:365'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let p = round_trip::<HiCses1>(SAMPLES[0]).parameters;
        assert_eq!((p.min_lead, p.max_lead), (Num::new(1), Num::new(360)));
        round_trip::<HiCses1>(SAMPLES[1]);
    }
}
