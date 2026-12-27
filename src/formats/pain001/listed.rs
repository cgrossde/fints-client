//! The pain.001 of a listed order (HICDB, HICSB): docs/standing-orders-design.md
//! section 5. One `PmtInf` with one `CdtTrfTxInf`, in one of the two
//! versions the builder writes.
//!
//! The document's namespace decides the version, not the HICDB/HICSB
//! descriptor: banks have been seen to send a descriptor that names
//! another version than the document (a descriptor of 001.001.03 around a
//! 001.002.03 document). A mismatch is logged. Bank data is not checked
//! against the SEPA character set; IBANs must parse, a BIC that does not
//! is read as absent.

use jiff::civil::Date;
use rust_decimal::Decimal;
use tracing::warn;

use super::{Pain001Version, names_version};
use crate::error::{FinTSError, Result};
use crate::formats::xml::Node;
use crate::types::{Bic, Iban};

/// What a listed order's pain.001 says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedPain {
    /// The version, from the document's namespace.
    pub version: Pain001Version,
    /// `Dbtr/Nm`; may be empty.
    pub debtor_name: String,
    /// `DbtrAcct/Id/IBAN`.
    pub debtor_iban: Iban,
    /// `ReqdExctnDt`: `Dt` (or the plain element in 001.003.03), or the
    /// calendar day of `DtTm`. `None` when absent. 1999-01-01 is kept as
    /// sent; the job decides what it means.
    pub execution_date: Option<Date>,
    /// `PmtId/EndToEndId`; `None` for `NOTPROVIDED` or empty.
    pub end_to_end_id: Option<String>,
    /// `Amt/InstdAmt`, EUR.
    pub amount: Decimal,
    /// `CdtrAgt/FinInstnId/BICFI` (or `BIC`).
    pub payee_bic: Option<Bic>,
    /// `Cdtr/Nm`.
    pub payee_name: String,
    /// `CdtrAcct/Id/IBAN`.
    pub payee_iban: Iban,
    /// `RmtInf/Ustrd`, several joined with nothing; a structured `Strd`
    /// as its text. Empty without `RmtInf`.
    pub purpose: String,
    /// The purpose came as `Strd` (a creditor reference), not `Ustrd`.
    pub structured: bool,
}

fn err(msg: impl Into<String>) -> FinTSError {
    FinTSError::Pain001(msg.into())
}

/// Read a listed order's pain.001. `descriptor` is the HICDB/HICSB SEPA
/// descriptor; it is compared with the document's namespace.
pub(crate) fn read(descriptor: &str, xml: &[u8]) -> Result<ListedPain> {
    let doc = Node::parse(xml).map_err(err)?;
    if doc.name != "Document" {
        return Err(err(format!("root element is {}, not Document", doc.name)));
    }
    let namespace = doc.attr("xmlns").unwrap_or_default();
    let version = Pain001Version::ALL
        .into_iter()
        .find(|v| names_version(namespace, *v))
        .ok_or_else(|| err(format!("unsupported pain.001 namespace {namespace:?}")))?;
    if !names_version(descriptor, version) {
        warn!(
            "[FinTS] Listed order: descriptor {descriptor:?} but the document is {}; read as the document says",
            version.name()
        );
    }
    let init = doc
        .child("CstmrCdtTrfInitn")
        .ok_or_else(|| err("no CstmrCdtTrfInitn"))?;
    let pmt = single(init, "PmtInf")?;
    let tx = single(pmt, "CdtTrfTxInf")?;

    let debtor_iban = iban(pmt.text_at(&["DbtrAcct", "Id", "IBAN"]), "DbtrAcct")?;
    let execution_date = pmt.child("ReqdExctnDt").map(date).transpose()?;
    let amount_node = tx
        .child("Amt")
        .and_then(|a| a.child("InstdAmt"))
        .ok_or_else(|| err("no Amt/InstdAmt"))?;
    match amount_node.attr("Ccy") {
        Some("EUR") => {}
        other => return Err(err(format!("amount in {other:?}, not EUR"))),
    }
    let amount: Decimal = amount_node
        .text
        .parse()
        .map_err(|_| err(format!("amount {:?}", amount_node.text)))?;
    let bic_tag = match version {
        Pain001Version::V001_001_09 => "BICFI",
        Pain001Version::V001_003_03 => "BIC",
    };
    // A BIC that does not parse is read as absent: the order stays
    // changeable and deletable (the IBAN identifies the payee; SEPA
    // transfers in EUR need no BIC).
    let payee_bic =
        tx.text_at(&["CdtrAgt", "FinInstnId", bic_tag])
            .and_then(|b| match Bic::parse(b) {
                Ok(bic) => Some(bic),
                Err(e) => {
                    warn!("[FinTS] Listed order: CdtrAgt BIC unreadable ({e}); read as absent");
                    None
                }
            });
    let purpose = tx.child("RmtInf").map(purpose).unwrap_or_default();
    let structured = tx.child("RmtInf").is_some_and(|r| {
        r.children("Ustrd").next().is_none() && r.children("Strd").next().is_some()
    });
    Ok(ListedPain {
        version,
        debtor_name: pmt.text_at(&["Dbtr", "Nm"]).unwrap_or_default().to_string(),
        debtor_iban,
        execution_date,
        end_to_end_id: tx
            .text_at(&["PmtId", "EndToEndId"])
            .filter(|id| *id != "NOTPROVIDED")
            .map(str::to_string),
        amount,
        payee_bic,
        payee_name: tx.text_at(&["Cdtr", "Nm"]).unwrap_or_default().to_string(),
        payee_iban: iban(tx.text_at(&["CdtrAcct", "Id", "IBAN"]), "CdtrAcct")?,
        purpose,
        structured,
    })
}

/// The one child `name` of `parent`: a listed order is a single transfer.
fn single<'a>(parent: &'a Node, name: &'a str) -> Result<&'a Node> {
    let mut all = parent.children(name);
    match (all.next(), all.next()) {
        (Some(n), None) => Ok(n),
        (None, _) => Err(err(format!("no {name}"))),
        (Some(_), Some(_)) => Err(err(format!("more than one {name}"))),
    }
}

fn iban(text: Option<&str>, what: &str) -> Result<Iban> {
    let text = text.ok_or_else(|| err(format!("no {what}/Id/IBAN")))?;
    Iban::parse(text).map_err(|e| err(format!("{what} IBAN: {e}")))
}

/// `ReqdExctnDt`: `<Dt>`, `<DtTm>` (its calendar day as written) or the
/// date as the element's own text (001.003.03).
fn date(node: &Node) -> Result<Date> {
    let text = node
        .text_at(&["Dt"])
        .or_else(|| node.text_at(&["DtTm"]))
        .or(Some(node.text.as_str()).filter(|t| !t.is_empty()))
        .ok_or_else(|| err("empty ReqdExctnDt"))?;
    text.get(..10)
        .and_then(|d| d.parse().ok())
        .filter(|_| text.len() == 10 || text.as_bytes()[10] == b'T')
        .ok_or_else(|| err(format!("ReqdExctnDt {text:?}")))
}

/// `Ustrd` texts joined with nothing; else the text of `Strd`, its parts
/// joined with a space.
fn purpose(rmt: &Node) -> String {
    let unstructured: String = rmt.children("Ustrd").map(|u| u.text.as_str()).collect();
    if !unstructured.is_empty() {
        return unstructured;
    }
    let mut parts = Vec::new();
    for s in rmt.children("Strd") {
        collect_text(s, &mut parts);
    }
    parts.join(" ")
}

fn collect_text<'a>(node: &'a Node, out: &mut Vec<&'a str>) {
    if !node.text.is_empty() {
        out.push(&node.text);
    }
    for c in &node.children {
        collect_text(c, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::pain001::{Pain001Descriptor, Pain001Input, PainIds, build};
    use std::str::FromStr;

    const URN_09: &str = "urn:iso:std:iso:20022:tech:xsd:pain.001.001.09";
    const URN_03: &str = "urn:iso:std:iso:20022:tech:xsd:pain.001.003.03";

    fn golden(name: &str) -> Vec<u8> {
        let path = format!("{}/tests/fixtures/pain/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn date(s: &str) -> Date {
        s.parse().unwrap()
    }

    /// A standing order as a bank lists it, in pain.001.001.09: the next
    /// execution as `DtTm` with an offset, NOTPROVIDED IDs, the purpose in
    /// two `Ustrd`.
    #[test]
    fn standing_order_in_001_001_09() {
        let p = read(URN_09, &golden("listed.standing.001.001.09.xml")).unwrap();
        assert_eq!(p.version, Pain001Version::V001_001_09);
        assert_eq!(p.debtor_name, "Erika Beispiel");
        assert_eq!(p.debtor_iban.as_str(), "DE02120300000000202051");
        assert_eq!(p.execution_date, Some(date("2027-01-15")));
        assert_eq!(p.end_to_end_id, None);
        assert_eq!(p.amount, Decimal::from_str("12.50").unwrap());
        assert_eq!(p.payee_bic.as_ref().map(Bic::as_str), Some("COBADEFFXXX"));
        assert_eq!(p.payee_name, "Max Muster");
        assert_eq!(p.payee_iban.as_str(), "DE89370400440532013000");
        assert_eq!(p.purpose, "Miete Januar und Nebenkosten");
    }

    /// The same order in the ISO-8859-1 it declares, and in UTF-8 under that
    /// wrong label.
    #[test]
    fn declared_latin1_order_is_read() {
        let xml = String::from_utf8(golden("listed.standing.001.001.09.xml"))
            .unwrap()
            .replace("UTF-8", "ISO-8859-1")
            .replace("Max Muster", "J\u{f6}rg M\u{fc}ller");
        assert!(xml.contains("ISO-8859-1"));
        let latin1 = encoding_rs::WINDOWS_1252.encode(&xml).0;
        assert!(std::str::from_utf8(&latin1).is_err());
        for bytes in [latin1.as_ref(), xml.as_bytes()] {
            let p = read(URN_09, bytes).unwrap();
            assert_eq!(p.payee_name, "J\u{f6}rg M\u{fc}ller");
        }
    }

    /// A scheduled transfer in pain.001.003.03: plain `ReqdExctnDt`, no BIC,
    /// no purpose, an empty debtor name.
    #[test]
    fn scheduled_transfer_in_001_003_03() {
        let p = read(URN_03, &golden("listed.scheduled.001.003.03.xml")).unwrap();
        assert_eq!(p.version, Pain001Version::V001_003_03);
        assert_eq!(p.debtor_name, "");
        assert_eq!(p.execution_date, Some(date("2027-02-01")));
        assert_eq!(p.end_to_end_id.as_deref(), Some("RE-2027-02"));
        assert_eq!(p.payee_bic, None);
        assert_eq!(p.purpose, "");
    }

    #[test]
    fn built_messages_read_back() {
        let debtor = Iban::parse("DE02120300000000202051").unwrap();
        let payee = Iban::parse("DE89370400440532013000").unwrap();
        let bic = Bic::parse("COBADEFFXXX").unwrap();
        for (version, urn) in [
            (Pain001Version::V001_001_09, URN_09),
            (Pain001Version::V001_003_03, URN_03),
        ] {
            for execution_date in [None, Some(date("2027-03-01"))] {
                let input = Pain001Input {
                    debtor_name: "Erika Beispiel",
                    debtor_iban: &debtor,
                    debtor_bic: None,
                    payee_name: "Max Muster",
                    payee_iban: &payee,
                    payee_bic: Some(&bic),
                    amount: Decimal::from_str("1.01").unwrap(),
                    purpose: "Test",
                    end_to_end_id: "E2E-1",
                    instant: false,
                    execution_date,
                };
                let ids = PainIds {
                    message_id: "FC20261117091530ABCDEFGH".into(),
                    payment_info_id: "FC20261117091530IJKLMNOP".into(),
                };
                let d = Pain001Descriptor {
                    version,
                    announced: urn.into(),
                };
                let built = build(&input, &d, &ids, "2026-11-17T10:15:30".parse().unwrap());
                let p = read(urn, &built.xml).unwrap();
                assert_eq!(p.version, version);
                assert_eq!(
                    p.execution_date,
                    Some(execution_date.unwrap_or(date("1999-01-01")))
                );
                assert_eq!(
                    (p.amount, p.purpose.as_str(), p.end_to_end_id.as_deref()),
                    (input.amount, "Test", Some("E2E-1"))
                );
                assert_eq!((&p.payee_iban, p.payee_bic.as_ref()), (&payee, Some(&bic)));
                assert_eq!(p.debtor_iban, debtor);
            }
        }
    }

    fn doc(ns: &str, pmt_inf: &str) -> Vec<u8> {
        format!(
            "<Document xmlns=\"{ns}\"><CstmrCdtTrfInitn><GrpHdr/>{pmt_inf}</CstmrCdtTrfInitn></Document>"
        )
        .into_bytes()
    }

    const TX: &str = "<CdtTrfTxInf><Amt><InstdAmt Ccy=\"EUR\">1.00</InstdAmt></Amt>\
        <Cdtr><Nm>X</Nm></Cdtr><CdtrAcct><Id><IBAN>DE89370400440532013000</IBAN></Id></CdtrAcct>\
        <RmtInf><Strd><CdtrRefInf><Ref>RF18539007547034</Ref></CdtrRefInf></Strd></RmtInf></CdtTrfTxInf>";

    fn pmt(date: &str, txs: &str) -> String {
        format!(
            "<PmtInf><ReqdExctnDt>{date}</ReqdExctnDt>\
             <DbtrAcct><Id><IBAN>DE02120300000000202051</IBAN></Id></DbtrAcct>{txs}</PmtInf>"
        )
    }

    /// A BIC the bank stored that does not parse leaves the order readable.
    #[test]
    fn unreadable_bic_is_absent() {
        let tx = TX.replace(
            "<Cdtr>",
            "<CdtrAgt><FinInstnId><BIC>COBA-DE</BIC></FinInstnId></CdtrAgt><Cdtr>",
        );
        let p = read(URN_03, &doc(URN_03, &pmt("1999-01-01", &tx))).unwrap();
        assert_eq!(p.payee_bic, None);
        assert_eq!(p.payee_iban.as_str(), "DE89370400440532013000");
    }

    #[test]
    fn structured_purpose_and_dates() {
        let p = read(URN_03, &doc(URN_03, &pmt("1999-01-01", TX))).unwrap();
        assert_eq!(p.purpose, "RF18539007547034");
        assert!(p.structured);
        assert_eq!(p.execution_date, Some(date("1999-01-01")));
        let p = read(URN_09, &doc(URN_09, &pmt("<Dt>2027-01-15</Dt>", TX))).unwrap();
        assert_eq!(p.execution_date, Some(date("2027-01-15")));
        let p = read(
            URN_09,
            &doc(URN_09, &pmt("<DtTm>2027-01-15T00:00:00</DtTm>", TX)),
        )
        .unwrap();
        assert_eq!(p.execution_date, Some(date("2027-01-15")));
    }

    /// The namespace decides; a descriptor that names the other version
    /// is only logged.
    #[test]
    fn namespace_wins_over_the_descriptor() {
        let p = read(URN_09, &doc(URN_03, &pmt("2027-01-15", TX))).unwrap();
        assert_eq!(p.version, Pain001Version::V001_003_03);
    }

    #[test]
    fn what_is_refused() {
        let cases = [
            (
                doc(
                    "urn:iso:std:iso:20022:tech:xsd:pain.001.001.03",
                    &pmt("2027-01-15", TX),
                ),
                "namespace",
            ),
            (
                doc(URN_03, &pmt("2027-01-15", &format!("{TX}{TX}"))),
                "more than one CdtTrfTxInf",
            ),
            (
                doc(
                    URN_03,
                    &format!("{}{}", pmt("2027-01-15", TX), pmt("2027-01-15", TX)),
                ),
                "more than one PmtInf",
            ),
            (
                doc(URN_03, &pmt("2027-01-15", &TX.replace("EUR", "CHF"))),
                "not EUR",
            ),
            (
                doc(URN_03, &pmt("2027-01-15", &TX.replace("DE89", "XX89"))),
                "CdtrAcct IBAN",
            ),
            (doc(URN_03, &pmt("15.01.2027", TX)), "ReqdExctnDt"),
            (doc(URN_03, "<PmtInf/>"), "no CdtTrfTxInf"),
            (b"<Document><x></Document>".to_vec(), "XML"),
        ];
        for (xml, want) in cases {
            let e = read(URN_03, &xml).unwrap_err().to_string();
            assert!(e.contains(want), "{want}: {e}");
        }
    }
}
