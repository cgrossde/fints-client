//! HICSLS, Terminierte SEPA-Überweisung löschen Parameter. Messages 2022,
//! C.10.2.2.4 and the data dictionary.

use crate::codec::{Code, DataElementGroup, Jn, Num, Segment};

/// Parameter Löschung terminierter SEPA-Überweisungen, version 1. Messages
/// 2022, data dictionary.
///
/// ```text
/// Nr. Name                              Typ  Format Länge Status Anzahl
///  1  Senden der Auftragsdaten erforderlich DE jn   #     M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct ScheduledDeleteParameters1 {
    /// 1 Senden der Auftragsdaten erforderlich.
    pub order_data_required: Jn,
}

/// HICSLS version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter Löschung terminierter SEPA-Überweisungen DEG M 1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICSLS", version = 1)]
pub struct HiCsls1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter Löschung terminierter SEPA-Überweisungen.
    pub parameters: ScheduledDeleteParameters1,
}

/// From the BPD of the recorded traces (DKB `N`, comdirect `J`).
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &["HICSLS:29:1:3+1+1+0+N'", "HICSLS:32:1:4+999+1+0+J'"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let p = round_trip::<HiCsls1>(SAMPLES[0]).parameters;
        assert_eq!(p.order_data_required, Jn::NO);
        let p = round_trip::<HiCsls1>(SAMPLES[1]).parameters;
        assert_eq!(p.order_data_required, Jn::YES);
    }
}
