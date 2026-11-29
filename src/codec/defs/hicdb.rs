//! HICDB, SEPA-Dauerauftragsbestand rückmelden. Messages 2022, C.10.2.3.4,
//! with the groups "Dauerauftragdetails" and "Aussetzung" of the data
//! dictionary.

use super::common::Kti1;
use crate::codec::{An, Bin, Btg, Code, Dat, DataElementGroup, Jn, Num, Segment, Vdat};

/// Dauerauftragdetails, version 3. Messages 2022, data dictionary.
///
/// ```text
/// Nr. Name                  Typ  Format Länge Status Anzahl
///  1  Erstmals ausführen am DE   vdat   #     M     1
///  2  Zeiteinheit           DE   code   1     M     1     M, W
///  3  Turnus                DE   num    ..2   M     1     > 0
///  4  Ausführungstag        DE   num    ..2   M     1     > 0
///  5  Letztmals ausführen am DE  vdat   #     O     1
/// ```
///
/// The dates are virtual (Formals B.4.2): an order on the 31st may name
/// `20270431`.
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct StandingOrderDetails3 {
    /// 1 Erstmals ausführen am.
    pub first: Vdat,
    /// 2 Zeiteinheit: `M` monthly, `W` weekly.
    #[de(len = 1)]
    pub unit: Code,
    /// 3 Turnus: every n months or weeks.
    #[de(max = 2)]
    pub interval: Num,
    /// 4 Ausführungstag: day of the month (1–30, 97–99) or weekday (1–7).
    #[de(max = 2)]
    pub day: Num,
    /// 5 Letztmals ausführen am.
    pub last: Option<Vdat>,
}

/// Aussetzung, version 3. Messages 2022, data dictionary.
///
/// ```text
/// Nr. Name                           Typ  Format Länge Status Anzahl
///  1  Aussetzung jährlich wiederkehrend DE jn   #     M     1
///  2  Aussetzen von                  DE   dat   #     O     1
///  3  Aussetzen bis                  DE   dat   #     C     1
///  4  Anzahl Aussetzungen            DE   num   ..2   C     1
///  5  Abweichender Betrag            DEG  btg   #     C     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, DataElementGroup)]
pub struct Suspension3 {
    /// 1 Aussetzung jährlich wiederkehrend.
    pub yearly: Jn,
    /// 2 Aussetzen von.
    pub from: Option<Dat>,
    /// 3 Aussetzen bis.
    pub until: Option<Dat>,
    /// 4 Anzahl Aussetzungen.
    #[de(max = 2)]
    pub count: Option<Num>,
    /// 5 Abweichender Betrag.
    pub amount: Option<Btg>,
}

/// HICDB version 1, one standing order per segment. Messages 2022,
/// C.10.2.3.4: the order "so, wie er zum nächsten Termin ausgeführt würde".
///
/// ```text
/// Nr. Name                       Typ  Format Länge Status Anzahl
///  1  Segmentkopf                DEG               M     1
///  2  Kontoverbindung international DEG kti  #     M     1
///  3  SEPA Descriptor            DE   an    ..256  M     1
///  4  SEPA pain message          DE   bin    ..    M     1
///  5  Auftragsidentifikation     DE   an    ..99   O     1
///  6  Dauerauftragdetails        DEG               M     1
///  7  Aussetzung                 DEG               O     1
///  8  Auftrag änderbar           DE   jn     #     O     1
///  9  Auftrag aussetzbar         DE   jn     #     O     1
/// 10  Auftrag löschbar           DE   jn     #     O     1
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Segment)]
#[segment(code = "HICDB", version = 1)]
pub struct HiCdb1 {
    /// 2 Kontoverbindung international.
    pub account: Kti1,
    /// 3 SEPA Descriptor.
    #[de(max = 256)]
    pub descriptor: An,
    /// 4 SEPA pain message.
    pub message: Bin,
    /// 5 Auftragsidentifikation.
    #[de(max = 99)]
    pub order_id: Option<An>,
    /// 6 Dauerauftragdetails.
    pub details: StandingOrderDetails3,
    /// 7 Aussetzung.
    pub suspension: Option<Suspension3>,
    /// 8 Auftrag änderbar.
    pub changeable: Option<Jn>,
    /// 9 Auftrag aussetzbar.
    pub suspendable: Option<Jn>,
    /// 10 Auftrag löschbar.
    pub deletable: Option<Jn>,
}

#[cfg(test)]
pub(crate) const SAMPLES: &[&str] = &[
    "HICDB:4:1:3+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.001.09+@11@<Document/>+DA0001+20270101:M:1:1:20271201++J++J'",
    "HICDB:5:1:3+DE00120300009900012345:BYLADEM1001+urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03+@11@<Document/>++20270131:W:2:5+N:20270601:20270901::12,5:EUR'",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::defs::testing::round_trip;
    use crate::codec::from_wire;

    #[test]
    fn wire_round_trips() {
        let v: HiCdb1 = round_trip(SAMPLES[0]);
        assert_eq!(v.order_id.as_ref().map(An::as_str), Some("DA0001"));
        assert_eq!(v.details.unit.as_str(), "M");
        assert_eq!(v.details.interval, Num::new(1));
        assert!(v.details.last.is_some());
        assert!(v.suspension.is_none());
        assert_eq!(v.changeable, Some(Jn::YES));
        assert_eq!(v.suspendable, None);
        assert_eq!(v.deletable, Some(Jn::YES));
        let v: HiCdb1 = round_trip(SAMPLES[1]);
        assert!(v.order_id.is_none());
        assert_eq!(v.details.unit.as_str(), "W");
        let s = v.suspension.unwrap();
        assert!(s.amount.is_some() && s.count.is_none());
    }

    #[test]
    fn the_details_are_mandatory() {
        let e = from_wire::<HiCdb1>(
            b"HICDB:4:1:3+DE00120300009900012345:BYLADEM1001+urn+@3@<a>+DA0001'",
        )
        .unwrap_err();
        assert!(e.field.starts_with("details"), "{}", e.field);
    }
}
