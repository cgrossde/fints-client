//! HICDNS, SEPA-Dauerauftrag ändern Parameter. Messages 2022, C.10.2.3.2
//! and the data dictionary.

use crate::codec::{Code, DataElementGroup, Dig, Jn, Num, Segment};

/// Parameter SEPA-Dauerauftrag ändern, version 1. Messages 2022, data
/// dictionary.
///
/// ```text
/// Nr. Name                              Typ  Format Länge Status Anzahl
///  1  Anzahl terminierter Änderungen    DE   num    1     M     1
///  2  Minimale Vorlaufzeit              DE   num    ..4   M     1
///  3  Maximale Vorlaufzeit              DE   num    ..4   M     1
///  4  CreditorAccount/Agent änderbar    DE   jn     #     M     1
///  5  Creditor änderbar                 DE   jn     #     M     1
///  6  InstructedAmount änderbar         DE   jn     #     M     1
///  7  RemittanceInformation änderbar    DE   jn     #     M     1
///  8  Erstes Ausführungsdatum änderbar  DE   jn     #     M     1
///  9  Zeiteinheit änderbar              DE   jn     #     M     1
/// 10  Turnus änderbar                   DE   jn     #     M     1
/// 11  Ausführungstag änderbar           DE   jn     #     M     1
/// 12  Letztes Ausführungsdatum änderbar DE   jn     #     M     1
/// 13  Turnus in Monaten                 DE   dig    ..24  M     1
/// 14  Ausführungstage pro Monat         DE   dig    ..64  M     1
/// 15  Turnus in Wochen                  DE   dig    ..104 O     1
/// 16  Ausführungstage pro Woche         DE   dig    ..7   C     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct StandingOrderChangeParameters1 {
    /// 1 Anzahl terminierter Änderungen.
    #[de(len = 1)]
    pub scheduled_changes: Num,
    /// 2 Minimale Vorlaufzeit (days).
    #[de(max = 4)]
    pub min_lead: Num,
    /// 3 Maximale Vorlaufzeit (days).
    #[de(max = 4)]
    pub max_lead: Num,
    /// 4 CreditorAccount/Agent änderbar.
    pub payee_account: Jn,
    /// 5 Creditor änderbar.
    pub payee_name: Jn,
    /// 6 InstructedAmount änderbar.
    pub amount: Jn,
    /// 7 RemittanceInformation änderbar.
    pub purpose: Jn,
    /// 8 Erstes Ausführungsdatum änderbar.
    pub first_execution: Jn,
    /// 9 Zeiteinheit änderbar.
    pub unit: Jn,
    /// 10 Turnus änderbar.
    pub interval: Jn,
    /// 11 Ausführungstag änderbar.
    pub day: Jn,
    /// 12 Letztes Ausführungsdatum änderbar.
    pub last_execution: Jn,
    /// 13 Turnus in Monaten: two digits per interval, `00` all.
    #[de(max = 24)]
    pub months: Dig,
    /// 14 Ausführungstage pro Monat: two digits per day, `00` all.
    #[de(max = 64)]
    pub month_days: Dig,
    /// 15 Turnus in Wochen: two digits per interval, `00` all; empty: no
    /// weekly orders.
    #[de(max = 104)]
    pub weeks: Option<Dig>,
    /// 16 Ausführungstage pro Woche: one digit per weekday (1 Monday), `0`
    /// all.
    #[de(max = 7)]
    pub week_days: Option<Dig>,
}

/// HICDNS version 1, bank parameter segment. Reference segment HKVVB.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Segmentkopf                    DEG               M     1
///  2  Maximale Anzahl Aufträge       DE   num    ..3   M     1
///  3  Anzahl Signaturen mindestens   DE   num     1    M     1
///  4  Sicherheitsklasse              DE   code    1    M     1
///  5  Parameter SEPA-Dauerauftrag ändern DEG        M     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDNS", version = 1)]
pub struct HiCdns1 {
    /// 2 Maximale Anzahl Aufträge.
    #[de(max = 3)]
    pub max_orders: Num,
    /// 3 Anzahl Signaturen mindestens.
    #[de(len = 1)]
    pub min_signatures: Num,
    /// 4 Sicherheitsklasse.
    #[de(len = 1)]
    pub security_class: Code,
    /// 5 Parameter SEPA-Dauerauftrag ändern.
    pub parameters: StandingOrderChangeParameters1,
}

/// From the BPD of the recorded traces: DKB (no weekly orders), comdirect.
#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HICDNS:24:1:3+1+1+0+0:0:30:N:N:J:J:J:J:J:J:J:0102030612:010203040506070809101112131415161718192021222324252627282930'",
    "HICDNS:35:1:4+999+1+0+0:1:365:J:J:J:J:J:J:J:J:J:0102030612:010203040506070809101112131415161718192021222324252627282930:01:12345'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;

    #[test]
    fn wire_round_trips() {
        let p = round_trip::<HiCdns1>(SAMPLES[0]).parameters;
        assert_eq!((p.min_lead, p.max_lead), (Num::new(0), Num::new(30)));
        assert_eq!((p.payee_account, p.amount), (Jn::NO, Jn::YES));
        assert_eq!(p.months.as_str(), "0102030612");
        assert!(p.weeks.is_none() && p.week_days.is_none());
        let p = round_trip::<HiCdns1>(SAMPLES[1]).parameters;
        assert_eq!(p.payee_account, Jn::YES);
        assert_eq!(p.weeks.as_ref().map(Dig::as_str), Some("01"));
        assert_eq!(p.week_days.as_ref().map(Dig::as_str), Some("12345"));
    }
}
