//! Listing standing orders (HKCDB 1) and scheduled transfers (HKCSB 1),
//! and creating, changing and deleting them:
//! docs/standing-orders-design.md section 4.

use super::transfer::Stage;
use super::*;
use crate::codec::defs::{HiCdb1, HiCsb1, StandingOrderDetails3};
use crate::codec::{Jn, RawSegment, Scalar, decode_segment};
use crate::formats::pain001::Pain001Version;
use crate::formats::pain001::{self, ListedPain, PainIds};
use crate::protocol::{FormatLists, VersionMismatch};
use crate::standing::{
    ExecutionDay, Interval, Listing, NextExecution, OrderSource, Payment, Schedule,
    ScheduledTransfer, StandingOrder, UnreadableOrder,
};
use crate::standing::{
    NewScheduledTransfer, NewStandingOrder, OrderChanged, OrderCreated, OrderDeleted,
    ScheduledTransferEdit, StandingOrderEdit,
};

/// The standing orders of `account` (HKCDB), all touchdown pages. Orders
/// that do not parse are in [`Listing::unreadable`].
///
/// Before changing an order, list again in the same session, right before
/// the user edits: the bank may have changed it since.
pub async fn standing_orders(
    dialog: &mut Dialog,
    account: &Account,
) -> Result<Step<Listing<StandingOrder>>> {
    dialog.ready()?;
    let descriptors = descriptors(dialog.bank_params(), Order::StandingOrders)?;
    dialog
        .start(JobInput::StandingOrders {
            account: account.clone(),
            descriptors,
            touchdown: None,
            found: Vec::new(),
        })
        .await?
        .into_step()
}

/// The scheduled transfers of `account` (HKCSB), all touchdown pages.
pub async fn scheduled_transfers(
    dialog: &mut Dialog,
    account: &Account,
) -> Result<Step<Listing<ScheduledTransfer>>> {
    dialog.ready()?;
    let descriptors = descriptors(dialog.bank_params(), Order::ScheduledTransfers)?;
    dialog
        .start(JobInput::ScheduledTransfers {
            account: account.clone(),
            descriptors,
            touchdown: None,
            found: Vec::new(),
        })
        .await?
        .into_step()
}

/// Create a scheduled transfer (HKCSE 1, docs/standing-orders-design.md
/// 4.6): `order.transfer`, run by the bank on `order.execution_date`.
///
/// Checks first ([`NewScheduledTransfer::check`] against the BPD and
/// today's date; the debtor name falls back to the UPD holder) and sends
/// nothing on an error; a bank without HKCSE is a
/// [`FinTSError::VersionMismatch`]. It then runs as a
/// [`transfer`](super::transfer()) does: with the payee check when HIVPPS
/// lists HKCSE ([`Step::NeedVopConfirmation`], [`Step::VopPending`]), then
/// the TAN. It ends in an [`OrderCreated`], a definite rejection
/// ([`FinTSError::Bank`], e.g. `9210` on the date), or
/// [`FinTSError::PaymentOutcomeUnknown`]: list the scheduled transfers
/// before trying again. The library never resends.
///
/// A `3030` notice says the date is no business day and when the bank
/// runs the order instead. A bank may leave a new order out of a listing
/// in the same dialog; a missing order is no reason to send it again.
///
/// Not cancel-safe (see [`Dialog`]).
pub async fn create_scheduled_transfer(
    dialog: &mut Dialog,
    order: &NewScheduledTransfer,
) -> Result<Step<OrderCreated>> {
    dialog.ready()?;
    let ids = PainIds::generate(Timestamp::now(), &mut rand::rng());
    let created = dialog.inner.now();
    let today = created.date();
    let job =
        PaymentJob::prepare_scheduled_create(dialog.bank_params(), order, today, &ids, created)?;
    dialog.inner.take_notices();
    dialog
        .run_payment(job, Vec::new(), Stage::First)
        .await?
        .into_step()
}

/// Create a standing order (HKCDE 1, docs/standing-orders-design.md
/// 4.6): `order.transfer`, run by the bank on `order.schedule`.
///
/// Checks first ([`NewStandingOrder::check`] against the BPD and today's
/// date; the debtor name falls back to the UPD holder) and sends nothing
/// on an error; a bank without HKCDE is a
/// [`FinTSError::VersionMismatch`]. It then runs as a
/// [`transfer`](super::transfer()) does: with the payee check when HIVPPS
/// lists HKCDE ([`Step::NeedVopConfirmation`], [`Step::VopPending`]), then
/// the TAN. It ends in an [`OrderCreated`], a definite rejection
/// ([`FinTSError::Bank`], e.g. `9210` "Turnus ist kein
/// Ausführungsturnus"), or [`FinTSError::PaymentOutcomeUnknown`]: list the
/// standing orders before trying again. The library never resends.
///
/// A bank may leave a new order out of a listing in the same dialog; a
/// missing order is no reason to send it again.
///
/// Not cancel-safe (see [`Dialog`]).
pub async fn create_standing_order(
    dialog: &mut Dialog,
    order: &NewStandingOrder,
) -> Result<Step<OrderCreated>> {
    dialog.ready()?;
    let ids = PainIds::generate(Timestamp::now(), &mut rand::rng());
    let created = dialog.inner.now();
    let today = created.date();
    let job =
        PaymentJob::prepare_standing_create(dialog.bank_params(), order, today, &ids, created)?;
    dialog.inner.take_notices();
    dialog
        .run_payment(job, Vec::new(), Stage::First)
        .await?
        .into_step()
}

/// Change a listed scheduled transfer (HKCSA 1,
/// docs/standing-orders-design.md 4.3) to `edit`, from
/// [`ScheduledTransfer::edit`].
///
/// Checks first ([`ScheduledTransferEdit::check`] against the BPD and
/// today's date; the debtor name falls back to the UPD holder) and sends
/// nothing on an error. The change then runs as a transfer does: with the
/// payee check when HIVPPS lists HKCSA ([`Step::NeedVopConfirmation`],
/// [`Step::VopPending`]), then the TAN. It ends in an [`OrderChanged`], a
/// definite rejection, or [`FinTSError::PaymentOutcomeUnknown`] with the
/// new pain.001's IDs: list again to see what the bank holds. The library
/// never resends.
///
/// The bank refuses one order after it was sent with a class 9 code,
/// [`FinTSError::Bank`] with the bank's text: `9010` ("zur Zeit nicht
/// änderbar", "bereits zur Löschung vorgemerkt", "Auftrag
/// inkonsistent") or `9210` ("Auftragsidentifikation unbekannt", a date
/// outside the lead time). The order may have changed since it was
/// listed: list again, in the same session, before the user edits.
///
/// Not cancel-safe (see [`Dialog`]).
pub async fn change_scheduled_transfer(
    dialog: &mut Dialog,
    edit: &ScheduledTransferEdit,
) -> Result<Step<OrderChanged>> {
    dialog.ready()?;
    let ids = PainIds::generate(Timestamp::now(), &mut rand::rng());
    let created = dialog.inner.now();
    let today = created.date();
    let job =
        PaymentJob::prepare_scheduled_change(dialog.bank_params(), edit, today, &ids, created)?;
    dialog.inner.take_notices();
    dialog
        .run_payment(job, Vec::new(), Stage::First)
        .await?
        .into_step()
}

/// Delete a listed scheduled transfer (HKCSL 1, 4.4).
///
/// Checks first ([`ScheduledTransfer::check_delete`]; an order without
/// order ID cannot be deleted) and sends nothing on an error. The order
/// data goes with it when HICSLS asks for it, built from the listed
/// values. No payee check unless HIVPPS lists HKCSL. It ends in an
/// [`OrderDeleted`], a definite rejection ([`FinTSError::Bank`], see
/// [`change_scheduled_transfer`]), or [`FinTSError::OrderOutcomeUnknown`]:
/// list again to see whether the order is still there.
///
/// Not cancel-safe (see [`Dialog`]).
pub async fn delete_scheduled_transfer(
    dialog: &mut Dialog,
    order: &ScheduledTransfer,
) -> Result<Step<OrderDeleted>> {
    dialog.ready()?;
    let ids = PainIds::generate(Timestamp::now(), &mut rand::rng());
    let created = dialog.inner.now();
    let job = PaymentJob::prepare_scheduled_delete(dialog.bank_params(), order, &ids, created)?;
    dialog.inner.take_notices();
    dialog
        .run_payment(job, Vec::new(), Stage::First)
        .await?
        .into_step()
}

/// Change a listed standing order (HKCDN 1,
/// docs/standing-orders-design.md 4.3) to `edit`, from
/// [`StandingOrder::edit`].
///
/// Checks first ([`StandingOrderEdit::check`] against the BPD and today's
/// date: only what the edit changes; the debtor name falls back to the UPD
/// holder) and sends nothing on an error. The change applies from the next
/// execution (no scheduled changes). It runs as a transfer does: with the
/// payee check when HIVPPS lists HKCDN, then the TAN. It ends in an
/// [`OrderChanged`], a definite rejection, or
/// [`FinTSError::PaymentOutcomeUnknown`] with the new pain.001's IDs: list
/// again to see what the bank holds. The library never resends.
///
/// The bank refuses one order after it was sent with a class 9 code,
/// [`FinTSError::Bank`] with the bank's text: `9010` ("zur Zeit nicht
/// änderbar", "Änderung bei diesem Dauerauftragstyp nicht möglich") or
/// `9210` ("Wert nicht änderbar", "Auftragsidentifikation unbekannt",
/// "Änderung des neu eingereichten Dauerauftrages erst am Folgetag
/// möglich"). List again, in the same session, before the user edits.
///
/// Not cancel-safe (see [`Dialog`]).
pub async fn change_standing_order(
    dialog: &mut Dialog,
    edit: &StandingOrderEdit,
) -> Result<Step<OrderChanged>> {
    dialog.ready()?;
    let ids = PainIds::generate(Timestamp::now(), &mut rand::rng());
    let created = dialog.inner.now();
    let today = created.date();
    let job =
        PaymentJob::prepare_standing_change(dialog.bank_params(), edit, today, &ids, created)?;
    dialog.inner.take_notices();
    dialog
        .run_payment(job, Vec::new(), Stage::First)
        .await?
        .into_step()
}

/// Delete a listed standing order (HKCDL 1, 4.4), at once.
///
/// Checks first ([`StandingOrder::check_delete`]; an order without order
/// ID is refused) and sends nothing on an error. The listed details always
/// go with it; the order data too when HICDLS asks for it, built from the
/// listed values. No payee check unless HIVPPS lists HKCDL. It ends in an
/// [`OrderDeleted`], a definite rejection ([`FinTSError::Bank`], see
/// [`change_standing_order`]), or [`FinTSError::OrderOutcomeUnknown`]:
/// list again to see whether the order is still there.
///
/// Not cancel-safe (see [`Dialog`]).
pub async fn delete_standing_order(
    dialog: &mut Dialog,
    order: &StandingOrder,
) -> Result<Step<OrderDeleted>> {
    dialog.ready()?;
    let ids = PainIds::generate(Timestamp::now(), &mut rand::rng());
    let created = dialog.inner.now();
    let job = PaymentJob::prepare_standing_delete(dialog.bank_params(), order, &ids, created)?;
    dialog.inner.take_notices();
    dialog
        .run_payment(job, Vec::new(), Stage::First)
        .await?
        .into_step()
}

/// The pain.001 descriptors the listing asks for; a [`VersionMismatch`] on
/// the order when the BPD does not offer it, on `pain.001` when HISPAS
/// names no version the reader knows. Nothing is sent then.
fn descriptors(params: &BankParams, order: Order) -> Result<Vec<String>> {
    params.order_version(order)?;
    let offered = params.bpd().map_or(&[][..], |b| b.sepa_formats(order));
    let descriptors = pain001::listing_descriptors(offered);
    if descriptors.is_empty() {
        return Err(FinTSError::VersionMismatch(VersionMismatch {
            code: SegmentType::new("pain.001"),
            offered: Vec::new(),
            implemented: Vec::new(),
            formats: Some(Box::new(FormatLists {
                offered: offered.to_vec(),
                implemented: Pain001Version::ALL
                    .iter()
                    .map(|v| v.name().to_string())
                    .collect(),
            })),
        }));
    }
    Ok(descriptors)
}

/// 3041: the bank has national (non-SEPA) orders too, to be listed with
/// HKDAB/HKTUB. No recorded bank offers those; the code stays a notice.
pub(super) fn note_national_orders(response: &Response, code: &str) {
    if response.all_codes().any(|c| c.code.as_str() == "3041") {
        warn!("[FinTS] {code}: the bank reports national orders (3041), which are not listed");
    }
}

fn unreadable(segment: &RawSegment, error: String) -> UnreadableOrder {
    warn!(
        "[FinTS] {}: an order could not be read: {error}",
        segment.segment_type()
    );
    UnreadableOrder {
        segment: segment.clone(),
        error,
    }
}

fn payment(p: &ListedPain) -> Payment {
    Payment {
        payee_name: p.payee_name.clone(),
        payee_iban: p.payee_iban.clone(),
        payee_bic: p.payee_bic.clone(),
        amount: p.amount,
        purpose: p.purpose.clone(),
        end_to_end_id: p.end_to_end_id.clone(),
    }
}

/// The HICDB segments of all pages as a listing.
pub(super) fn read_standing(
    account: &Account,
    segments: &[RawSegment],
    today: Date,
) -> Listing<StandingOrder> {
    let mut listing = Listing {
        orders: Vec::new(),
        unreadable: Vec::new(),
    };
    for raw in segments {
        match standing_order(account, raw, today) {
            Ok(order) => listing.orders.push(order),
            Err(e) => listing.unreadable.push(unreadable(raw, e)),
        }
    }
    listing
}

fn standing_order(
    account: &Account,
    raw: &RawSegment,
    today: Date,
) -> std::result::Result<StandingOrder, String> {
    let (_, s) = decode_segment::<HiCdb1>(raw).map_err(|e| e.to_string())?;
    let pain = pain001::read(s.descriptor.as_str(), &s.message.0).map_err(|e| e.to_string())?;
    let schedule = schedule(&s.details)?;
    let next_execution = match pain.execution_date {
        Some(d) if d != placeholder() && d >= today => Some(NextExecution {
            date: d,
            computed: false,
        }),
        _ => schedule.next_on_or_after(today).map(|date| NextExecution {
            date,
            computed: true,
        }),
    };
    let first_as_sent = match s.details.first.to_wire() {
        Ok(crate::codec::DataElement::Text(t)) => Some(t),
        _ => None,
    };
    Ok(StandingOrder {
        account: account.clone(),
        order_id: s.order_id.map(|id| id.as_str().to_string()),
        payment: payment(&pain),
        schedule,
        next_execution,
        suspended: s.suspension.is_some(),
        changeable: s.changeable.map(Jn::value),
        deletable: s.deletable.map(Jn::value),
        source: OrderSource {
            descriptor: s.descriptor.as_str().to_string(),
            debtor_name: pain.debtor_name,
            first_as_sent,
            structured_purpose: pain.structured,
        },
    })
}

/// 1999-01-01, the date a client sends when the bank decides
/// (Messages C.10.2.3).
fn placeholder() -> Date {
    jiff::civil::date(1999, 1, 1)
}

/// "Dauerauftragdetails": `M` monthly on day 1–30, 97–99; `W` weekly on
/// day 1–7.
fn schedule(d: &StandingOrderDetails3) -> std::result::Result<Schedule, String> {
    let interval = u8::try_from(d.interval.value()).ok().filter(|n| *n > 0);
    let (every, day) = match d.unit.as_str() {
        "M" => (
            interval.filter(|n| *n <= 12).map(Interval::Months),
            ExecutionDay::of_month(d.day.value()),
        ),
        "W" => (
            interval.filter(|n| *n <= 52).map(Interval::Weeks),
            ExecutionDay::of_week(d.day.value()),
        ),
        other => return Err(format!("time unit {other:?}")),
    };
    let every = every.ok_or_else(|| format!("interval {}", d.interval.value()))?;
    let day = day.ok_or_else(|| format!("execution day {}", d.day.value()))?;
    Ok(Schedule {
        first: d.first.clamped(),
        last: d.last.map(|l| l.clamped()),
        every,
        day,
    })
}

/// The HICSB segments of all pages as a listing.
pub(super) fn read_scheduled(
    account: &Account,
    segments: &[RawSegment],
) -> Listing<ScheduledTransfer> {
    let mut listing = Listing {
        orders: Vec::new(),
        unreadable: Vec::new(),
    };
    for raw in segments {
        match scheduled_transfer(account, raw) {
            Ok(order) => listing.orders.push(order),
            Err(e) => listing.unreadable.push(unreadable(raw, e)),
        }
    }
    listing
}

fn scheduled_transfer(
    account: &Account,
    raw: &RawSegment,
) -> std::result::Result<ScheduledTransfer, String> {
    let (_, s) = decode_segment::<HiCsb1>(raw).map_err(|e| e.to_string())?;
    let pain = pain001::read(s.descriptor.as_str(), &s.message.0).map_err(|e| e.to_string())?;
    let execution_date = pain
        .execution_date
        .ok_or_else(|| "no ReqdExctnDt".to_string())?;
    Ok(ScheduledTransfer {
        account: account.clone(),
        order_id: s.order_id.map(|id| id.as_str().to_string()),
        payment: payment(&pain),
        execution_date,
        changeable: s.changeable.map(Jn::value),
        deletable: s.deletable.map(Jn::value),
        source: OrderSource {
            descriptor: s.descriptor.as_str().to_string(),
            debtor_name: pain.debtor_name,
            first_as_sent: None,
            structured_purpose: pain.structured,
        },
    })
}
