//! HICDES, SEPA-Dauerauftrag einrichten Parameter. Messages 2022,
//! C.10.2.3.1 and the data dictionary.

use crate::codec::{Code, DataElementGroup, Dig, Num, Segment};

/// Parameter SEPA-Dauerauftrag einrichten, version 1. Messages 2022, data
/// dictionary.
///
/// ```text
/// Nr. Name                                  Typ  Format Länge Status Anzahl
///  1  Maximale Anzahl Verwendungszweckzeilen DE  num    ..2   M     1
///  2  Minimale Vorlaufzeit                  DE   num    ..4   M     1
///  3  Maximale Vorlaufzeit                  DE   num    ..4   M     1
///  4  Turnus in Monaten                     DE   dig    ..24  M     1
///  5  Ausführungstage pro Monat             DE   dig    ..64  M     1
///  6  Turnus in Wochen                      DE   dig    ..104 O     1
///  7  Ausführungstage pro Woche             DE   dig    ..7   C     1
/// ```
///
/// The data dictionary says field 1 is superfluous and a client is not to
/// check it.
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct StandingOrderCreateParameters1 {
    /// 1 Maximale Anzahl Verwendungszweckzeilen (not checked).
    #[de(max = 2)]
    pub max_purpose_lines: Num,
    /// 2 Minimale Vorlaufzeit (days).
    #[de(max = 4)]
    pub min_lead: Num,
    /// 3 Maximale Vorlaufzeit (days).
    #[de(max = 4)]
    pub max_lead: Num,
    /// 4 Turnus in Monaten: two digits per interval, `00` all.
    #[de(max = 24)]
    pub months: Dig,
    /// 5 Ausführungstage pro Monat: two digits per day, `00` all.
    #[de(max = 64)]
    pub month_days: Dig,
    /// 6 Turnus in Wochen: two digits per interval, `00` all; empty: no
    /// weekly orders.
    #[de(max = 104)]
    pub weeks: Option<Dig>,
    /// 7 Ausführungstage pro Woche: one digit per weekday (1 Monday), `0`
    /// all.
    #[de(max = 7)]
    pub week_days: Option<Dig>,
}

/// HICDES version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter SEPA-Dauerauftrag einrichten DEG M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDES", version = 1)]
pub struct HiCdes1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter SEPA-Dauerauftrag einrichten.
    pub parameters: StandingOrderCreateParameters1,
}

/// From the BPD of the recorded traces: DKB (no weekly orders), comdirect.
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HICDES:21:1:4+1+1+0+1:1:30:0102030612:010203040506070809101112131415161718192021222324252627282930'",
    "HICDES:33:1:4+999+1+0+10:1:365:0102030612:010203040506070809101112131415161718192021222324252627282930:01:12345'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let p = round_trip::<HiCdes1>(SAMPLES[0]).parameters;
        assert_eq!((p.min_lead, p.max_lead), (Num::new(1), Num::new(30)));
        assert_eq!(p.months.as_str(), "0102030612");
        assert!(p.weeks.is_none() && p.week_days.is_none());
        let p = round_trip::<HiCdes1>(SAMPLES[1]).parameters;
        assert_eq!(p.max_purpose_lines, Num::new(10));
        assert_eq!(p.weeks.as_ref().map(Dig::as_str), Some("01"));
        assert_eq!(p.week_days.as_ref().map(Dig::as_str), Some("12345"));
    }
}
