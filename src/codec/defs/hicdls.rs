//! HICDLS, SEPA-Dauerauftrag löschen Parameter. Messages 2022, C.10.2.3.6
//! and the data dictionary.

use crate::codec::{Code, DataElementGroup, Jn, Num, Segment};

/// Parameter SEPA-Dauerauftrag löschen, version 1. Messages 2022, data
/// dictionary.
///
/// ```text
/// Nr. Name                              Typ  Format Länge Status Anzahl
///  1  Minimale Vorlaufzeit              DE   num    ..4   M     1
///  2  Maximale Vorlaufzeit              DE   num    ..4   M     1
///  3  Löschung terminierbar             DE   jn     #     M     1
///  4  Senden der Auftragsdaten erforderlich DE jn   #     M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct StandingOrderDeleteParameters1 {
    /// 1 Minimale Vorlaufzeit (days).
    #[de(max = 4)]
    pub min_lead: Num,
    /// 2 Maximale Vorlaufzeit (days).
    #[de(max = 4)]
    pub max_lead: Num,
    /// 3 Löschung terminierbar.
    pub scheduled_delete: Jn,
    /// 4 Senden der Auftragsdaten erforderlich.
    pub order_data_required: Jn,
}

/// HICDLS version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter SEPA-Dauerauftrag löschen DEG       M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDLS", version = 1)]
pub struct HiCdls1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter SEPA-Dauerauftrag löschen.
    pub parameters: StandingOrderDeleteParameters1,
}

/// From the BPD of the recorded traces (DKB, comdirect).
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HICDLS:22:1:3+1+1+0+1:30:N:N'",
    "HICDLS:37:1:4+999+1+0+1:1:N:N'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let p = round_trip::<HiCdls1>(SAMPLES[0]).parameters;
        assert_eq!((p.min_lead, p.max_lead), (Num::new(1), Num::new(30)));
        assert_eq!(p.order_data_required, Jn::NO);
        let p = round_trip::<HiCdls1>(SAMPLES[1]).parameters;
        assert_eq!(p.max_lead, Num::new(1));
    }
}
