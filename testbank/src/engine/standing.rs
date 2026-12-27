//! Standing orders and scheduled transfers in the test bank: the listings
//! HKCDB 1 and HKCSB 1 (Messages C.10.2.3.4, C.10.2.2.3), answered from
//! [`StandingModel`](crate::model::StandingModel), with touchdown paging.
//! New orders (HKCSE, HKCDE) and the changes and deletes of listed
//! orders, carried out in `payments`, are applied to the listing.

use fints_client::codec::defs::{
    HiCdb1, HiCsb1, HkCdb1, HkCsb1, StandingOrderDetails3, SupportedPainMessages1,
};
use fints_client::codec::{Bin, Code, Jn, RawSegment, Vdat};
use jiff::civil::Date;

use super::{DialogState, an, decode, kti_of, num};
use crate::model::{
    Account, BankModel, ListedScheduledTransfer, ListedStandingOrder, Payment, ReqdExctnDt,
    StandingModel,
};
use crate::response::{Answer, Feedback, Reply};

/// The parameter segments of the model, as the bank sends them.
pub(super) fn parameters(s: &StandingModel) -> Vec<Reply> {
    s.params
        .iter()
        .map(|(code, version, body)| Reply::Raw {
            code,
            version: *version,
            body: body.to_string(),
        })
        .collect()
}

/// A scheduled transfer as the bank holds it now: as listed, with the
/// changes and deletes carried out since; or as created since.
#[derive(Debug, Clone)]
pub(super) struct CurrentScheduled {
    pub account: String,
    pub order_id: Option<String>,
    pub payee_name: String,
    pub payee_iban: String,
    pub amount: String,
    pub purpose: String,
    pub date: Date,
    pub changeable: Option<bool>,
    pub deletable: Option<bool>,
}

impl CurrentScheduled {
    fn of(o: &ListedScheduledTransfer) -> Self {
        Self {
            account: o.account.into(),
            order_id: o.order_id.map(str::to_string),
            payee_name: o.payee_name.into(),
            payee_iban: o.payee_iban.clone(),
            amount: o.amount.into(),
            purpose: o.purpose.into(),
            date: o.date,
            changeable: o.changeable,
            deletable: o.deletable,
        }
    }
}

/// A standing order as the bank holds it now: as listed, with the changes
/// and deletes carried out since.
#[derive(Debug, Clone)]
pub(super) struct CurrentStanding {
    pub account: String,
    pub order_id: Option<String>,
    pub payee_name: String,
    pub payee_iban: String,
    pub amount: String,
    pub purpose: String,
    pub first: Date,
    pub unit: String,
    pub interval: u8,
    pub day: u8,
    pub last: Option<Date>,
    pub next: Date,
    pub changeable: Option<bool>,
    pub deletable: Option<bool>,
    pub unreadable: bool,
}

impl CurrentStanding {
    fn of(o: &ListedStandingOrder) -> Self {
        Self {
            account: o.account.into(),
            order_id: o.order_id.map(str::to_string),
            payee_name: o.payee_name.into(),
            payee_iban: o.payee_iban.clone(),
            amount: o.amount.into(),
            purpose: o.purpose.into(),
            first: o.first,
            unit: o.unit.into(),
            interval: o.interval,
            day: o.day,
            last: o.last,
            next: o.next,
            changeable: o.changeable,
            deletable: o.deletable,
            unreadable: o.unreadable,
        }
    }

    /// The first-date element as the listing sends it.
    pub fn first_as_listed(&self, s: &StandingModel) -> Date {
        if s.first_is_next {
            self.next
        } else {
            self.first
        }
    }
}

/// The standing orders of the model with `done` applied in order. A new or
/// changed order's sent first date is its first; at a bank that lists the
/// next execution in that element ([`StandingModel::first_is_next`]) it is
/// also the next.
pub(super) fn current_standing(
    m: &BankModel,
    s: &StandingModel,
    done: &[Payment],
) -> Vec<CurrentStanding> {
    let mut orders: Vec<CurrentStanding> = s.standing.iter().map(CurrentStanding::of).collect();
    for d in done {
        let Some(id) = d.order_id.as_deref() else {
            continue;
        };
        let at = orders
            .iter()
            .position(|o| o.order_id.as_deref() == Some(id));
        match (d.order, at) {
            ("HKCDE", _) => orders.extend(created_standing(m, d)),
            ("HKCDL", Some(i)) => {
                orders.remove(i);
            }
            ("HKCDN", Some(i)) => {
                let o = &mut orders[i];
                o.payee_name = d.payee_name.clone();
                o.payee_iban = d.payee_iban.clone();
                o.amount = d.amount.to_string();
                o.purpose = d.purpose.clone();
                if let Some(sent) = &d.details {
                    if s.first_is_next {
                        o.next = sent.first;
                    }
                    o.first = sent.first;
                    o.unit = sent.unit.clone();
                    o.interval = sent.interval;
                    o.day = sent.day;
                    o.last = sent.last;
                }
                if let Some(new) = &d.new_order_id {
                    o.order_id = Some(new.clone());
                }
            }
            _ => {}
        }
    }
    orders
}

/// The scheduled transfers of the model with `done` applied in order.
pub(super) fn current_scheduled(
    m: &BankModel,
    s: &StandingModel,
    done: &[Payment],
) -> Vec<CurrentScheduled> {
    let mut orders: Vec<CurrentScheduled> = s.scheduled.iter().map(CurrentScheduled::of).collect();
    for d in done {
        let Some(id) = d.order_id.as_deref() else {
            continue;
        };
        let at = orders
            .iter()
            .position(|o| o.order_id.as_deref() == Some(id));
        match (d.order, at) {
            ("HKCSE", _) => orders.extend(created(m, d)),
            ("HKCSL", Some(i)) => {
                orders.remove(i);
            }
            ("HKCSA", Some(i)) => {
                let o = &mut orders[i];
                o.payee_name = d.payee_name.clone();
                o.payee_iban = d.payee_iban.clone();
                o.amount = d.amount.to_string();
                o.purpose = d.purpose.clone();
                if let Some(date) = d.execution_date {
                    o.date = date;
                }
                if let Some(new) = &d.new_order_id {
                    o.order_id = Some(new.clone());
                }
            }
            _ => {}
        }
    }
    orders
}

/// The standing order an HKCDE created, without flags.
fn created_standing(m: &BankModel, d: &Payment) -> Option<CurrentStanding> {
    let account = m
        .accounts
        .iter()
        .find(|a| a.iban.as_ref() == Some(&d.debtor_iban))?;
    let sent = d.details.as_ref()?;
    Some(CurrentStanding {
        account: account.number.clone(),
        order_id: d.order_id.clone(),
        payee_name: d.payee_name.clone(),
        payee_iban: d.payee_iban.clone(),
        amount: d.amount.to_string(),
        purpose: d.purpose.clone(),
        first: sent.first,
        unit: sent.unit.clone(),
        interval: sent.interval,
        day: sent.day,
        last: sent.last,
        next: sent.first,
        changeable: None,
        deletable: None,
        unreadable: false,
    })
}

/// The scheduled transfer an HKCSE created, without flags.
fn created(m: &BankModel, d: &Payment) -> Option<CurrentScheduled> {
    let account = m
        .accounts
        .iter()
        .find(|a| a.iban.as_ref() == Some(&d.debtor_iban))?;
    Some(CurrentScheduled {
        account: account.number.clone(),
        order_id: d.order_id.clone(),
        payee_name: d.payee_name.clone(),
        payee_iban: d.payee_iban.clone(),
        amount: d.amount.to_string(),
        purpose: d.purpose.clone(),
        date: d.execution_date?,
        changeable: None,
        deletable: None,
    })
}

/// HKCDB or HKCSB on account `a`; `done` holds the new orders, changes and
/// deletes carried out so far.
pub(super) fn list(
    m: &BankModel,
    dialog: &mut DialogState,
    done: &[Payment],
    a: &Account,
    job: &str,
    raw: &RawSegment,
) -> Result<Answer, String> {
    let s = m
        .standing
        .as_ref()
        .ok_or_else(|| format!("{job}: the model lists no orders"))?;
    let (formats, touchdown) = match job {
        "HKCDB" => {
            let r = decode::<HkCdb1>(raw)?;
            if r.order_id.is_some() || r.max_entries.is_some() {
                return Err("HKCDB: order ID or maximum count sent".into());
            }
            (r.formats, r.touchdown)
        }
        _ => {
            let r = decode::<HkCsb1>(raw)?;
            if r.from.is_some() || r.to.is_some() || r.max_entries.is_some() {
                return Err("HKCSB: period or maximum count sent (HICSBS N:N)".into());
            }
            (r.formats, r.touchdown)
        }
    };
    check_formats(m, &formats)?;
    if !formats.descriptors.iter().any(|d| d.as_str() == s.pain) {
        return Ok(Answer::error("9210", "pain-Version nicht unterstützt"));
    }
    // Orders created in this dialog, when the bank lists them later.
    let hidden = |i: usize, d: &Payment| {
        s.created_listed_later && matches!(d.order, "HKCSE" | "HKCDE") && i >= dialog.done_at_open
    };
    let done: Vec<Payment> = done
        .iter()
        .enumerate()
        .filter(|(i, d)| !hidden(*i, d))
        .map(|(_, d)| d.clone())
        .collect();
    let replies: Vec<Reply> = match job {
        "HKCDB" => current_standing(m, s, &done)
            .iter()
            .filter(|o| o.account == a.number)
            .map(|o| standing_order(m, s, a, o))
            .collect(),
        _ => current_scheduled(m, s, &done)
            .iter()
            .filter(|o| o.account == a.number)
            .map(|o| scheduled_transfer(m, s, a, o))
            .collect(),
    };
    if replies.is_empty() {
        return Ok(Answer::code("3010", "Keine Aufträge vorhanden"));
    }
    let key = |point: &str| format!("{job}/{}/{point}", a.number);
    let start = match touchdown.as_ref().map(|t| t.as_str()) {
        None => 0,
        Some(point) => {
            if !dialog.touchdowns.contains(&key(point)) {
                return Err(format!("touchdown point {point} was not issued"));
            }
            point
                .strip_prefix("TD-")
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(|| format!("touchdown point {point} is not the bank's"))?
        }
    };
    let total = replies.len();
    let end = m
        .jobs
        .get(job)
        .and_then(|j| j.page_size)
        .map_or(total, |p| (start + p).min(total));
    let mut answer = Answer::default();
    for r in replies.into_iter().take(end).skip(start) {
        answer = answer.with_data(r);
    }
    if end < total {
        let point = format!("TD-{end}");
        dialog.touchdowns.insert(key(&point));
        return Ok(answer.with(
            Feedback::new("3040", "Es liegen weitere Informationen vor").with_params(&[&point]),
        ));
    }
    let mut answer = answer.with(Feedback::new("0020", "Auftrag ausgeführt"));
    if s.answer_3041 {
        answer = answer.with(Feedback::new("3041", "Es liegen nationale Aufträge vor"));
    }
    Ok(answer)
}

/// Every descriptor of the request must be one of HISPAS.
fn check_formats(m: &BankModel, f: &SupportedPainMessages1) -> Result<(), String> {
    let offered = m
        .payments
        .as_ref()
        .map(|p| p.hkccs_formats.as_slice())
        .unwrap_or_default();
    match f
        .descriptors
        .iter()
        .find(|d| !offered.contains(&d.as_str()))
    {
        Some(d) => Err(format!("descriptor {} is not in HISPAS", d.as_str())),
        None if f.descriptors.is_empty() => Err("no pain descriptor".into()),
        None => Ok(()),
    }
}

fn standing_order(m: &BankModel, s: &StandingModel, a: &Account, o: &CurrentStanding) -> Reply {
    let date = match s.reqd_exctn_dt {
        ReqdExctnDt::Next => o.next,
        ReqdExctnDt::First => o.first,
        ReqdExctnDt::Placeholder => jiff::civil::date(1999, 1, 1),
    };
    let currency = if o.unreadable { "CHF" } else { "EUR" };
    let pain = pain001(
        s.pain,
        m,
        a,
        date,
        currency,
        &o.payee_name,
        &o.payee_iban,
        &o.amount,
        &o.purpose,
    );
    let vdat = |d: Date| Vdat::new(d).expect("a date the codec takes");
    HiCdb1 {
        account: kti_of(m, a),
        descriptor: an(s.pain),
        message: Bin(pain.into_bytes()),
        order_id: o.order_id.as_deref().map(an),
        details: StandingOrderDetails3 {
            first: vdat(o.first_as_listed(s)),
            unit: Code::new(&o.unit).expect("M or W"),
            interval: num(o.interval),
            day: num(o.day),
            last: o.last.map(vdat),
        },
        suspension: None,
        changeable: o.changeable.map(Jn),
        suspendable: None,
        deletable: o.deletable.map(Jn),
    }
    .into()
}

fn scheduled_transfer(
    m: &BankModel,
    s: &StandingModel,
    a: &Account,
    o: &CurrentScheduled,
) -> Reply {
    let pain = pain001(
        s.pain,
        m,
        a,
        o.date,
        "EUR",
        &o.payee_name,
        &o.payee_iban,
        &o.amount,
        &o.purpose,
    );
    HiCsb1 {
        account: kti_of(m, a),
        descriptor: an(s.pain),
        message: Bin(pain.into_bytes()),
        order_id: o.order_id.as_deref().map(an),
        deletable: o.deletable.map(Jn),
        changeable: o.changeable.map(Jn),
    }
    .into()
}

/// A listed order's pain.001: one transfer, `ReqdExctnDt` as `<Dt>` in
/// 001.001.09 and plain in 001.003.03, IDs `NOTPROVIDED`.
#[allow(clippy::too_many_arguments)]
fn pain001(
    namespace: &str,
    m: &BankModel,
    a: &Account,
    date: Date,
    currency: &str,
    payee_name: &str,
    payee_iban: &str,
    amount: &str,
    purpose: &str,
) -> String {
    let v09 = namespace.ends_with("pain.001.001.09");
    let date = if v09 {
        format!("<Dt>{date}</Dt>")
    } else {
        date.to_string()
    };
    let bic = if v09 { "BICFI" } else { "BIC" };
    let iban = a.iban.as_deref().unwrap_or_default();
    let debtor_bic = m.bic_of(a);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<Document xmlns=\"{namespace}\"><CstmrCdtTrfInitn>\
<GrpHdr><MsgId>NOTPROVIDED</MsgId><CreDtTm>2026-01-01T00:00:00</CreDtTm><NbOfTxs>1</NbOfTxs>\
<CtrlSum>{amount}</CtrlSum><InitgPty><Nm>NOTPROVIDED</Nm></InitgPty></GrpHdr>\
<PmtInf><PmtInfId>NOTPROVIDED</PmtInfId><PmtMtd>TRF</PmtMtd><NbOfTxs>1</NbOfTxs>\
<CtrlSum>{amount}</CtrlSum><PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl></PmtTpInf>\
<ReqdExctnDt>{date}</ReqdExctnDt><Dbtr><Nm>{debtor}</Nm></Dbtr>\
<DbtrAcct><Id><IBAN>{iban}</IBAN></Id></DbtrAcct>\
<DbtrAgt><FinInstnId><{bic}>{debtor_bic}</{bic}></FinInstnId></DbtrAgt><ChrgBr>SLEV</ChrgBr>\
<CdtTrfTxInf><PmtId><EndToEndId>NOTPROVIDED</EndToEndId></PmtId>\
<Amt><InstdAmt Ccy=\"{currency}\">{amount}</InstdAmt></Amt>\
<Cdtr><Nm>{payee_name}</Nm></Cdtr><CdtrAcct><Id><IBAN>{payee_iban}</IBAN></Id></CdtrAcct>\
<RmtInf><Ustrd>{purpose}</Ustrd></RmtInf></CdtTrfTxInf></PmtInf></CstmrCdtTrfInitn></Document>",
        debtor = a.holder,
    )
}
