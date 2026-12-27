//! Listing standing orders and scheduled transfers (HKCDB, HKCSB), and
//! creating, changing and deleting them (HKCSE, HKCSA, HKCSL), against the
//! bank profiles of the test bank: docs/standing-orders-design.md,
//! sections 4 and 8.

use std::sync::Arc;

use fints_client::jobs::{
    self, AnyResume, BankClient, Cancelled, Credentials, Dialog, ExecutionDay, Instant, Interval,
    InvalidReason, JobKind, LeadDays, Listing, NewScheduledTransfer, NewStandingOrder, OrderStatus,
    PausedDialog, Phase, Schedule, ScheduledTransfer, StandingOrder, Step, Support, Transfer,
    TransferField,
};
use fints_client::{
    Account, Allowance, BankConfig, Category, FinTSError, Pin, ProductId, SessionState, UserId,
    VersionMismatch,
};
use fints_client_testbank::{
    BankHandle, BankModel, Fault, JobSpec, Payee, ReqdExctnDt, TESTBANK_NOW, TESTBANK_TODAY,
    TanRule, TestBank, iban_de, profiles,
};
use jiff::civil::{Weekday, date};
use rust_decimal::Decimal;

fn client(handle: &BankHandle) -> BankClient {
    let m = handle.model();
    let config = BankConfig::new(m.name, m.blz, m.bic, "in-process://testbank");
    BankClient::new(config, ProductId::new("TEST-123"))
        .with_transport(Arc::new(handle.clone()))
        .with_now(TESTBANK_NOW)
}

fn creds(m: &BankModel) -> Credentials {
    Credentials::new(UserId::new(&m.customer.user_id), Pin::new(&m.customer.pin))
}

/// Log in, approving a decoupled TAN or entering a typed one.
async fn open(handle: &BankHandle) -> Dialog {
    open_with(&client(handle), handle).await
}

async fn open_with(client: &BankClient, handle: &BankHandle) -> Dialog {
    let m = handle.model();
    let state = SessionState::new(
        &fints_client::Blz::new(&m.blz),
        &UserId::new(&m.customer.user_id),
    );
    let (mut dialog, mut step) = jobs::open(client, &creds(&m), &state).await.unwrap();
    loop {
        step = match step {
            Step::Done(_) => return dialog,
            Step::NeedTan(c, r) => match c.kind {
                jobs::TanKind::Typed { .. } => dialog.submit_tan(r, "123456").await.unwrap(),
                jobs::TanKind::Decoupled { .. } => dialog.poll(r).await.unwrap(),
            },
            other => panic!("{other:?}"),
        };
    }
}

/// The first account of the model, as the client names it.
fn account(m: &BankModel) -> Account {
    let a = &m.accounts[0];
    Account::new(a.iban.as_deref().unwrap(), m.bic_of(a)).unwrap()
}

/// Run a step to its end, approving decoupled TANs; the number of TAN
/// steps on the way.
async fn finish<T: jobs::JobValue + std::fmt::Debug>(
    dialog: &mut Dialog,
    mut step: Step<T>,
) -> (jobs::Completed<T>, usize) {
    let mut tans = 0;
    loop {
        step = match step {
            Step::Done(done) => return (done, tans),
            Step::NeedTan(c, r) => {
                tans += 1;
                match c.kind {
                    jobs::TanKind::Typed { .. } => dialog.submit_tan(r, "123456").await.unwrap(),
                    jobs::TanKind::Decoupled { .. } => dialog.poll(r).await.unwrap(),
                }
            }
            other => panic!("{other:?}"),
        };
    }
}

fn orders_sent(handle: &BankHandle, code: &str) -> usize {
    handle.requests().iter().filter(|r| r.has(code)).count()
}

fn with_standing(
    mut m: BankModel,
    f: impl FnOnce(&mut fints_client_testbank::StandingModel),
) -> BankModel {
    f(m.standing.as_mut().unwrap());
    m
}

/// The DKB model with the orders as the generic reader test wants them:
/// the bank's next date in `ReqdExctnDt`, the true first date.
fn generic_dkb() -> BankModel {
    with_standing(profiles::dkb(), |s| {
        s.reqd_exctn_dt = ReqdExctnDt::Next;
        s.first_is_next = false;
    })
}

/// The reader: payee, amount, purpose, schedule, flags; a future
/// `ReqdExctnDt` is the bank's next date.
#[tokio::test]
async fn listing_reads_payment_schedule_and_next_date() {
    let handle = TestBank::new(generic_dkb()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let step = jobs::standing_orders(&mut dialog, &account(&m))
        .await
        .unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    let listing = done.value;
    assert!(listing.unreadable.is_empty(), "{:?}", listing.unreadable);
    assert_eq!(listing.orders.len(), 2);

    let monthly = &listing.orders[0];
    assert_eq!(
        monthly.order_id.as_deref(),
        Some("00000000-0000-3000-8000-000000000001")
    );
    assert_eq!(monthly.payment.payee_name, "Anna Beispiel");
    assert_eq!(
        monthly.payment.payee_iban.as_str(),
        iban_de("87654321", "0000000042")
    );
    assert_eq!(monthly.payment.amount.to_string(), "1.00");
    assert_eq!(monthly.payment.purpose, "Testauftrag monatlich");
    assert_eq!(monthly.payment.end_to_end_id, None);
    assert_eq!(monthly.schedule.first, date(2026, 1, 15));
    assert_eq!(monthly.schedule.every, Interval::Months(1));
    assert_eq!(monthly.schedule.day, ExecutionDay::Day(15));
    assert_eq!((monthly.changeable, monthly.deletable), (None, None));
    assert!(!monthly.suspended);
    let next = monthly.next_execution.unwrap();
    assert_eq!((next.date, next.computed), (date(2026, 7, 15), false));

    let weekly = &listing.orders[1];
    assert_eq!(weekly.schedule.every, Interval::Weeks(2));
    assert_eq!(
        weekly.schedule.day,
        ExecutionDay::Weekday(jiff::civil::Weekday::Friday)
    );
    assert_eq!(weekly.schedule.last, Some(date(2026, 12, 31)));

    let step = jobs::scheduled_transfers(&mut dialog, &account(&m))
        .await
        .unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    let t = &done.value.orders[0];
    assert_eq!(t.execution_date, date(2026, 8, 3));
    assert_eq!(t.payment.purpose, "Testueberweisung terminiert");
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// DKB as seen live: HKTAN sent with the listing (HIPINS `J`), answered
/// 3076 without a challenge; the first-date element holds the next
/// execution and `ReqdExctnDt` none, so the date is computed and falls on
/// it; pain.001.001.09 only (HISPAS also lists 001.001.03, which the
/// reader does not know).
#[tokio::test]
async fn dkb_lists_with_hktan_and_no_challenge() {
    let handle = TestBank::new(profiles::dkb()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let step = jobs::standing_orders(&mut dialog, &account(&m))
        .await
        .unwrap();
    let (done, tans) = finish(&mut dialog, step).await;
    assert_eq!(tans, 0);
    let monthly = &done.value.orders[0];
    let next = monthly.next_execution.unwrap();
    assert_eq!(monthly.schedule.first, date(2026, 7, 15));
    assert_eq!((next.date, next.computed), (date(2026, 7, 15), true));

    let hkcdb = handle
        .requests()
        .into_iter()
        .find(|r| r.has("HKCDB"))
        .unwrap();
    assert!(hkcdb.has("HKTAN"));
    let wire = String::from_utf8_lossy(&hkcdb.raw).to_string();
    assert!(wire.contains("pain.001.001.09"), "{wire}");
    assert!(!wire.contains("pain.001.001.03"), "{wire}");
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// comdirect as seen live: on the clearing account, whose UPD lists
/// neither job, both are refused with 9380; the dialog goes on. Both of
/// the bank's spellings of pain.001.003.03 are asked for.
#[tokio::test]
async fn comdirect_refuses_listing_on_clearing_account() {
    let handle = TestBank::new(profiles::comdirect()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    for scheduled in [false, true] {
        let err = if scheduled {
            let step = jobs::scheduled_transfers(&mut dialog, &account(&m)).await;
            step.unwrap_err()
        } else {
            let step = jobs::standing_orders(&mut dialog, &account(&m)).await;
            step.unwrap_err()
        };
        let FinTSError::Bank(e) = &err else {
            panic!("{err:?}")
        };
        assert!(e.to_string().contains("9380"), "{e}");
    }
    let hkcdb = handle
        .requests()
        .into_iter()
        .find(|r| r.has("HKCDB"))
        .unwrap();
    let wire = String::from_utf8_lossy(&hkcdb.raw).to_string();
    assert!(
        wire.contains("pain.001.003.03:urn?:iso?:std?:iso?:20022?:tech?:xsd?:pain.001.003.03.xsd"),
        "{wire}"
    );
    dialog.end().await.unwrap();
}

/// A bank that asks a decoupled TAN for the listing: the dialog freezes at
/// the TAN and thaws in a new process.
#[tokio::test]
async fn listing_with_a_decoupled_tan_across_freeze_and_thaw() {
    let mut m = profiles::dkb();
    m.jobs.get_mut("HKCDB").unwrap().server_tan = TanRule::Required;
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let step = jobs::standing_orders(&mut dialog, &account(&m))
        .await
        .unwrap();
    let Step::NeedTan(_, _resume) = step else {
        panic!("a TAN expected: {step:?}")
    };
    let json = dialog.freeze().unwrap().to_json().unwrap();
    let paused = PausedDialog::from_json(&json).unwrap();
    let Some(AnyResume::StandingOrders(resume)) = paused.pending() else {
        panic!("a standing-order ticket")
    };
    let mut dialog = Dialog::thaw(paused, &client(&handle), &creds(&m)).unwrap();
    let step = dialog.poll(resume).await.unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    assert_eq!(done.value.orders.len(), 2);
    assert_eq!(orders_sent(&handle, "HKCDB"), 1);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// Pages of one order each, a TAN on each page, the
/// unreadable order next to the good ones, 3041 as a notice.
#[tokio::test]
async fn pages_unreadable_orders_and_3041() {
    let mut m = with_standing(profiles::dkb(), |s| {
        s.standing[1].unreadable = true;
        s.answer_3041 = true;
    });
    let job = m.jobs.get_mut("HKCDB").unwrap();
    (job.page_size, job.server_tan) = (Some(1), TanRule::Required);
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let step = jobs::standing_orders(&mut dialog, &account(&m))
        .await
        .unwrap();
    // The model asks for a TAN on each page (`TanRule::Required`), each
    // approved on the second status request: two TAN steps per page.
    let (done, tans) = finish(&mut dialog, step).await;
    assert_eq!(tans, 4);
    let Listing { orders, unreadable } = done.value;
    assert_eq!(orders.len(), 1);
    assert_eq!(unreadable.len(), 1);
    assert!(
        unreadable[0].error.contains("not EUR"),
        "{}",
        unreadable[0].error
    );
    assert_eq!(unreadable[0].segment.segment_type(), "HICDB");
    assert!(
        done.notices
            .iter()
            .any(|n| n.code().is_some_and(|c| c.code.as_str() == "3041")),
        "{:?}",
        done.notices
    );
    assert_eq!(orders_sent(&handle, "HKCDB"), 2);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// No orders: 3010 is an empty listing (DKB, live 2026-11-29).
#[tokio::test]
async fn no_orders_is_an_empty_listing() {
    let m = with_standing(profiles::dkb(), |s| {
        s.standing.clear();
        s.scheduled.clear();
    });
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    for scheduled in [false, true] {
        let len = if scheduled {
            let step = jobs::scheduled_transfers(&mut dialog, &account(&m))
                .await
                .unwrap();
            finish(&mut dialog, step).await.0.value.orders.len()
        } else {
            let step = jobs::standing_orders(&mut dialog, &account(&m))
                .await
                .unwrap();
            finish(&mut dialog, step).await.0.value.orders.len()
        };
        assert_eq!(len, 0);
    }
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A `ReqdExctnDt` of 1999-01-01 or of the first execution (past) gives a
/// computed next date.
#[tokio::test]
async fn next_date_is_computed_without_a_future_reqd_exctn_dt() {
    for rule in [ReqdExctnDt::Placeholder, ReqdExctnDt::First] {
        let m = with_standing(generic_dkb(), |s| s.reqd_exctn_dt = rule);
        let handle = TestBank::new(m).handle();
        let m = handle.model();
        let mut dialog = open(&handle).await;
        let step = jobs::standing_orders(&mut dialog, &account(&m))
            .await
            .unwrap();
        let orders = finish(&mut dialog, step).await.0.value.orders;
        let next = orders[0].next_execution.unwrap();
        assert_eq!(
            (next.date, next.computed),
            (date(2026, 6, 15), true),
            "{rule:?}"
        );
        assert_eq!(
            orders[0].schedule.next_on_or_after(TESTBANK_TODAY),
            Some(next.date)
        );
        // Weekly every two weeks on Friday from 2026-06-01: 06-05, 06-19.
        let weekly = orders[1].next_execution.unwrap();
        assert_eq!(weekly.date, date(2026, 6, 19), "{rule:?}");
        dialog.end().await.unwrap();
    }
}

/// Capabilities: the jobs per account and the bank-wide rules of both
/// profiles; Consorsbank has none.
#[tokio::test]
async fn capabilities_report_listings_and_rules() {
    let handle = TestBank::new(profiles::dkb()).handle();
    let dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    let giro = &caps.accounts[0];
    for job in [JobKind::StandingOrders, JobKind::ScheduledTransfers] {
        let c = giro.job(job).unwrap();
        assert!(
            matches!(c.support, Support::Available { version: 1, .. }),
            "{job:?}"
        );
        assert_eq!(c.tan_required, Some(true), "{job:?}");
    }
    let rules = caps.standing_orders.as_ref().unwrap();
    let change = rules.change.as_ref().unwrap();
    assert!(!change.fields.payee_account && change.fields.amount);
    assert_eq!(change.months, [1, 2, 3, 6, 12]);
    assert!(change.weeks.is_empty());
    assert_eq!(
        caps.scheduled_transfers
            .as_ref()
            .unwrap()
            .change
            .unwrap()
            .max,
        360
    );

    let handle = TestBank::new(profiles::comdirect()).handle();
    let dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    let c = caps.accounts[0].job(JobKind::StandingOrders).unwrap();
    assert_eq!(c.tan_required, Some(false));
    assert_eq!(c.upd, fints_client::Allowance::No);
    let change = caps
        .standing_orders
        .as_ref()
        .unwrap()
        .change
        .as_ref()
        .unwrap();
    assert!(change.fields.payee_account);
    assert_eq!(change.weeks, [1]);
    assert!(caps.scheduled_transfers.as_ref().unwrap().delete);

    let handle = TestBank::new(profiles::consorsbank()).handle();
    let dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    assert!(caps.standing_orders.is_none() && caps.scheduled_transfers.is_none());
    assert!(matches!(
        caps.accounts[0]
            .job(JobKind::StandingOrders)
            .unwrap()
            .support,
        Support::NotOffered
    ));
}

/// No pain.001 version in common: nothing is sent.
#[tokio::test]
async fn no_readable_pain_version_sends_nothing() {
    let mut m = profiles::dkb();
    m.payments.as_mut().unwrap().hkccs_formats =
        vec!["urn:iso:std:iso:20022:tech:xsd:pain.001.001.03"];
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let before = handle.requests().len();
    let err = jobs::standing_orders(&mut dialog, &account(&m))
        .await
        .unwrap_err();
    let FinTSError::VersionMismatch(VersionMismatch { code, .. }) = &err else {
        panic!("{err:?}")
    };
    assert_eq!(code.as_str(), "pain.001");
    assert_eq!(handle.requests().len(), before);
    dialog.end().await.unwrap();
}

/// A bank without the listing: a version mismatch on the order.
#[tokio::test]
async fn bank_without_listing_reports_not_offered() {
    let mut m = profiles::comdirect();
    m.jobs.remove("HKCSB");
    m.standing
        .as_mut()
        .unwrap()
        .params
        .retain(|p| p.0 != "HICSBS");
    m.jobs.insert("HKCDB", JobSpec::new(&[1]));
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let err = jobs::scheduled_transfers(&mut dialog, &account(&m))
        .await
        .unwrap_err();
    assert!(matches!(err, FinTSError::VersionMismatch(_)), "{err:?}");
    dialog.end().await.unwrap();
}

// ── Changing and deleting scheduled transfers (design 4.3, 4.4) ─────────

/// The DKB model with the payee of the synthetic orders in the payee
/// check registry, so a check of the unchanged payee is a clean match.
fn dkb_with_payee() -> BankModel {
    let mut m = profiles::dkb();
    m.payments.as_mut().unwrap().payees.push(Payee::new(
        &iban_de("87654321", "0000000042"),
        "Anna Beispiel",
    ));
    m
}

/// DKB with a challenge on a delete (live, DKB waives it: 3076), for the
/// tests of a delete paused at its TAN.
fn dkb_deletes_with_tan() -> BankModel {
    let mut m = dkb_with_payee();
    for code in ["HKCDL", "HKCSL"] {
        m.jobs.get_mut(code).unwrap().server_tan = TanRule::AsHipins;
    }
    m
}

async fn scheduled(dialog: &mut Dialog, m: &BankModel) -> Listing<ScheduledTransfer> {
    let step = jobs::scheduled_transfers(dialog, &account(m))
        .await
        .unwrap();
    finish(dialog, step).await.0.value
}

fn request_with(handle: &BankHandle, code: &str) -> String {
    let r = handle
        .requests()
        .into_iter()
        .find(|r| r.has(code))
        .unwrap_or_else(|| panic!("no {code} sent"));
    String::from_utf8_lossy(&r.raw).to_string()
}

/// An amount and date change at DKB: HKVPP + HKCSA + HKTAN. The payee is
/// as listed, so DKB answers HKVPP with 3091 ("nicht benötigt") and no
/// result, and asks for the TAN in the same answer (live 2026-12-01); the
/// next listing shows the change.
#[tokio::test]
async fn dkb_changes_a_scheduled_transfer_with_payee_check_and_tan() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let listing = scheduled(&mut dialog, &m).await;
    let order = &listing.orders[0];
    let mut edit = order.edit();
    edit.payment.amount = Decimal::new(101, 2);
    edit.execution_date = date(2026, 7, 15);
    let step = jobs::change_scheduled_transfer(&mut dialog, &edit)
        .await
        .unwrap();
    let (done, tans) = finish(&mut dialog, step).await;
    assert!(tans > 0, "HIPINS J");
    let changed = done.value;
    assert_eq!(changed.order_id, "00000000-0000-3000-8000-000000000003");
    assert_eq!(changed.previous_order_id, None);
    assert_eq!(changed.status, OrderStatus::Executed);
    assert!(changed.payee_check.as_ref().unwrap().payees.is_empty());

    let wire = request_with(&handle, "HKCSA");
    assert!(wire.contains("HKVPP"), "{wire}");
    assert_eq!(orders_sent(&handle, "HKVPA"), 0, "no HKVPA after 3091");
    assert!(
        wire.contains("pain.001.001.09"),
        "the listed version: {wire}"
    );
    assert!(wire.contains("<Dt>2026-07-15</Dt>"), "{wire}");

    let again = scheduled(&mut dialog, &m).await;
    let order = &again.orders[0];
    assert_eq!(order.payment.amount, Decimal::new(101, 2));
    assert_eq!(order.execution_date, date(2026, 7, 15));
    assert_eq!(order.payment.purpose, "Testueberweisung terminiert");
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A changed payee name that does not match: the user confirms the
/// payee check, then the TAN; the bank gives the order a new ID.
#[tokio::test]
async fn scheduled_change_with_a_close_match_and_a_new_order_id() {
    let m = with_standing(dkb_with_payee(), |s| s.new_order_id_on_change = true);
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let listing = scheduled(&mut dialog, &m).await;
    let old_id = listing.orders[0].order_id.clone().unwrap();
    let mut edit = listing.orders[0].edit();
    edit.payment.payee_name = "Anna Beispel".into();
    let step = jobs::change_scheduled_transfer(&mut dialog, &edit)
        .await
        .unwrap();
    let Step::NeedVopConfirmation(confirmation, resume) = step else {
        panic!("a payee check confirmation: {step:?}")
    };
    assert!(!confirmation.result.all_match());
    let step = dialog.confirm_vop(resume).await.unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    assert_eq!(done.value.order_id, format!("{old_id}-1"));
    assert_eq!(
        done.value.previous_order_id.as_deref(),
        Some(old_id.as_str())
    );

    let again = scheduled(&mut dialog, &m).await;
    assert_eq!(
        again.orders[0].order_id.as_deref(),
        Some(format!("{old_id}-1").as_str())
    );
    assert_eq!(again.orders[0].payment.payee_name, "Anna Beispel");
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// Checked before contact: a date outside HICSAS, an order the bank
/// marks not changeable, an order without ID. Nothing is sent.
#[tokio::test]
async fn scheduled_change_is_checked_before_sending() {
    let m = with_standing(dkb_with_payee(), |s| {
        s.scheduled[0].changeable = Some(false)
    });
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let listing = scheduled(&mut dialog, &m).await;
    let order = listing.orders[0].clone();
    let rules = dialog
        .capabilities(&[])
        .scheduled_transfers
        .clone()
        .unwrap();

    let mut not_changeable = order.edit();
    not_changeable.payment.amount = Decimal::new(2, 0);
    let invalid = not_changeable.check(&rules, TESTBANK_TODAY).unwrap_err();
    assert_eq!(
        (invalid.field, invalid.reason),
        (TransferField::OrderId, InvalidReason::NotChangeable)
    );
    let err = jobs::change_scheduled_transfer(&mut dialog, &not_changeable)
        .await
        .unwrap_err();
    assert!(matches!(err, FinTSError::InvalidTransfer(_)), "{err:?}");

    let mut flexible = order.clone();
    flexible.changeable = None;
    let mut today = flexible.edit();
    today.execution_date = TESTBANK_TODAY;
    let invalid = today.check(&rules, TESTBANK_TODAY).unwrap_err();
    assert_eq!(
        (invalid.field, invalid.reason),
        (TransferField::ExecutionDate, InvalidReason::OutsideLeadTime)
    );
    let mut far = flexible.edit();
    far.execution_date = date(2027, 7, 1);
    assert!(far.check(&rules, TESTBANK_TODAY).is_err(), "past 360 days");
    let mut bad_name = flexible.edit();
    bad_name.payment.payee_name = "Anna ✓".into();
    assert_eq!(
        bad_name.check(&rules, TESTBANK_TODAY).unwrap_err().field,
        TransferField::PayeeName
    );
    assert!(flexible.edit().check(&rules, TESTBANK_TODAY).is_ok());

    let mut no_id = flexible.clone();
    no_id.order_id = None;
    assert_eq!(
        no_id
            .edit()
            .check(&rules, TESTBANK_TODAY)
            .unwrap_err()
            .reason,
        InvalidReason::Missing
    );
    assert_eq!(
        no_id.check_delete(&rules).unwrap_err().reason,
        InvalidReason::Missing
    );
    let err = jobs::delete_scheduled_transfer(&mut dialog, &no_id)
        .await
        .unwrap_err();
    assert!(matches!(err, FinTSError::InvalidTransfer(_)), "{err:?}");
    assert_eq!(
        orders_sent(&handle, "HKCSA") + orders_sent(&handle, "HKCSL"),
        0
    );
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// HKCSL without order data (DKB's HICSLS `N`) and with it (`J`, as at
/// comdirect, built from the listed values); no payee check; the order is
/// gone from the next listing. A second delete of the same order is the
/// bank's 9210, a definite rejection, and the dialog goes on.
#[tokio::test]
async fn delete_scheduled_transfer_without_and_with_order_data() {
    for data_required in [false, true] {
        let m = with_standing(dkb_with_payee(), |s| {
            if data_required {
                for p in s.params.iter_mut().filter(|(c, _, _)| *c == "HICSLS") {
                    p.2 = "1+1+0+J";
                }
            }
        });
        let handle = TestBank::new(m).handle();
        let m = handle.model();
        let mut dialog = open(&handle).await;
        let listing = scheduled(&mut dialog, &m).await;
        let order = &listing.orders[0];
        let step = jobs::delete_scheduled_transfer(&mut dialog, order)
            .await
            .unwrap();
        let (done, tans) = finish(&mut dialog, step).await;
        assert_eq!(tans, 0, "HIPINS J, but DKB answers 3076 (live 2026-12-01)");
        assert_eq!(done.value.status, OrderStatus::Executed);
        assert_eq!(done.value.order_id, *order.order_id.as_ref().unwrap());

        let wire = request_with(&handle, "HKCSL");
        assert!(!wire.contains("HKVPP"), "{wire}");
        assert_eq!(wire.contains("pain.001.001.09"), data_required, "{wire}");
        assert!(scheduled(&mut dialog, &m).await.orders.is_empty());

        let err = jobs::delete_scheduled_transfer(&mut dialog, order)
            .await
            .unwrap_err();
        let FinTSError::Bank(e) = &err else {
            panic!("{err:?}")
        };
        assert_eq!(e.code().code.as_str(), "9210", "{e}");
        assert_eq!(err.kind(), Category::Rejected);
        assert!(matches!(dialog.phase(), Phase::Open));
        dialog.end().await.unwrap();
        handle.assert_clean();
    }
}

/// An unreadable answer after the HKCSL went out leaves the bank's
/// decision unknown: [`FinTSError::OrderOutcomeUnknown`] with the order
/// ID; after an HKCSA it is [`FinTSError::PaymentOutcomeUnknown`] with
/// the pain.001 IDs. A cancel at the delete's TAN says the delete was
/// submitted.
#[tokio::test]
async fn delete_outcome_unknown_and_cancel_at_the_tan() {
    let handle = TestBank::new(dkb_deletes_with_tan())
        .tamper_clear(|req, segments| {
            if !req.has("HKCSL") && !req.has("HKCSA") {
                return segments;
            }
            segments
                .into_iter()
                .map(|s| {
                    if s.starts_with(b"HITAN:") {
                        b"HITAN:5:7:4+X?:Y:Z+1:2:3+9+9+9+9+9'".to_vec()
                    } else {
                        s
                    }
                })
                .collect()
        })
        .handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let listing = scheduled(&mut dialog, &m).await;
    let order = &listing.orders[0];
    let err = jobs::delete_scheduled_transfer(&mut dialog, order)
        .await
        .unwrap_err();
    let FinTSError::OrderOutcomeUnknown {
        order: code,
        order_id,
    } = &err
    else {
        panic!("{err:?}")
    };
    assert_eq!(
        (code.as_str(), order_id),
        ("HKCSL", order.order_id.as_ref().unwrap())
    );
    assert_eq!(err.kind(), Category::OutcomeUnknown);

    // A change carries a pain.001: its IDs, as for a transfer.
    let order = &scheduled(&mut dialog, &m).await.orders[0];
    let err = jobs::change_scheduled_transfer(&mut dialog, &order.edit())
        .await
        .unwrap_err();
    let FinTSError::PaymentOutcomeUnknown { message_id, .. } = &err else {
        panic!("{err:?}")
    };
    assert!(!message_id.is_empty());

    let handle = TestBank::new(dkb_deletes_with_tan()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let listing = scheduled(&mut dialog, &m).await;
    let order = &listing.orders[0];
    let Step::NeedTan(_, resume) = jobs::delete_scheduled_transfer(&mut dialog, order)
        .await
        .unwrap()
    else {
        panic!("a TAN")
    };
    assert_eq!(
        dialog.cancel(resume).unwrap(),
        Cancelled::DeleteSubmitted {
            order_id: order.order_id.clone().unwrap()
        }
    );
    dialog.end().await.unwrap();
}

/// A change paused at its TAN freezes and thaws as an order-change ticket.
#[tokio::test]
async fn scheduled_change_across_freeze_and_thaw() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let listing = scheduled(&mut dialog, &m).await;
    let mut edit = listing.orders[0].edit();
    edit.payment.purpose = "Geaendert".into();
    let step = jobs::change_scheduled_transfer(&mut dialog, &edit)
        .await
        .unwrap();
    assert!(matches!(step, Step::NeedTan(..)), "{step:?}");
    let json = dialog.freeze().unwrap().to_json().unwrap();
    let paused = PausedDialog::from_json(&json).unwrap();
    let Some(AnyResume::OrderChange(resume)) = paused.pending() else {
        panic!("an order-change ticket")
    };
    let mut dialog = Dialog::thaw(paused, &client(&handle), &creds(&m)).unwrap();
    // The DKB app approves on a poll.
    let step = dialog.poll(resume).await.unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    assert_eq!(done.value.status, OrderStatus::Executed);
    assert_eq!(
        scheduled(&mut dialog, &m).await.orders[0].payment.purpose,
        "Geaendert"
    );
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// The change and delete jobs in the capabilities.
#[tokio::test]
async fn capabilities_report_change_and_delete() {
    let handle = TestBank::new(profiles::dkb()).handle();
    let dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    for job in [
        JobKind::ChangeScheduledTransfer,
        JobKind::DeleteScheduledTransfer,
    ] {
        let c = caps.accounts[0].job(job).unwrap();
        assert!(
            matches!(c.support, Support::Available { version: 1, .. }),
            "{job:?}"
        );
        assert_eq!(c.tan_required, Some(true), "{job:?}");
    }
}

/// A listed order the bank stored with a purpose our rules for a new
/// transfer refuse (a character outside the SEPA text set): its amount
/// can be changed (the purpose goes as listed), it can be deleted with and
/// without order data; only a field the caller changes is checked.
#[tokio::test]
async fn listed_values_outside_our_rules_do_not_block_change_or_delete() {
    for data_required in [false, true] {
        let m = with_standing(dkb_with_payee(), |s| {
            s.scheduled[0].purpose = "Miete \u{2713} Januar";
            if data_required {
                for p in s.params.iter_mut().filter(|(c, _, _)| *c == "HICSLS") {
                    p.2 = "1+1+0+J";
                }
            }
        });
        let handle = TestBank::new(m).handle();
        let m = handle.model();
        let mut dialog = open(&handle).await;
        let rules = dialog
            .capabilities(&[])
            .scheduled_transfers
            .clone()
            .unwrap();
        let order = scheduled(&mut dialog, &m).await.orders[0].clone();
        assert_eq!(order.payment.purpose, "Miete \u{2713} Januar");

        let mut bad = order.edit();
        bad.payment.purpose = "Neu \u{2713}".into();
        assert_eq!(
            bad.check(&rules, TESTBANK_TODAY).unwrap_err().field,
            TransferField::Purpose
        );

        let mut edit = order.edit();
        edit.payment.amount = Decimal::new(101, 2);
        let step = jobs::change_scheduled_transfer(&mut dialog, &edit)
            .await
            .unwrap();
        finish(&mut dialog, step).await;
        let order = scheduled(&mut dialog, &m).await.orders[0].clone();
        assert_eq!(
            (order.payment.amount, order.payment.purpose.as_str()),
            (Decimal::new(101, 2), "Miete \u{2713} Januar")
        );

        let step = jobs::delete_scheduled_transfer(&mut dialog, &order)
            .await
            .unwrap();
        finish(&mut dialog, step).await;
        assert!(scheduled(&mut dialog, &m).await.orders.is_empty());
        dialog.end().await.unwrap();
        handle.assert_clean();
    }
}

/// A bank that confirms a listing's TAN without the listing and without
/// 3010: the order is sent again once; a second such answer is an error
/// (the data is missing), never an empty listing, and no third TAN.
#[tokio::test]
async fn answer_without_data_after_a_tan_is_sent_again_once_then_an_error() {
    let mut m = profiles::dkb();
    m.jobs.get_mut("HKCSB").unwrap().server_tan = TanRule::Required;
    let handle = TestBank::new(m)
        .tamper_clear(|req, segments| {
            if req.has("HKCSB") {
                return segments;
            }
            segments
                .into_iter()
                .filter(|s| !s.starts_with(b"HICSB:"))
                .collect()
        })
        .handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let mut step = jobs::scheduled_transfers(&mut dialog, &account(&m))
        .await
        .unwrap();
    let err = loop {
        let next = match step {
            Step::NeedTan(c, r) => match c.kind {
                jobs::TanKind::Typed { .. } => dialog.submit_tan(r, "123456").await,
                jobs::TanKind::Decoupled { .. } => dialog.poll(r).await,
            },
            other => panic!("{other:?}"),
        };
        match next {
            Ok(s) => step = s,
            Err(e) => break e,
        }
    };
    assert!(matches!(err, FinTSError::InvalidResponse(_)), "{err:?}");
    assert_eq!(orders_sent(&handle, "HKCSB"), 2);
    dialog.end().await.unwrap();
}

// ── Changing and deleting standing orders (design 4.3, 4.4) ─────────────

async fn standing(dialog: &mut Dialog, m: &BankModel) -> Listing<StandingOrder> {
    let step = jobs::standing_orders(dialog, &account(m)).await.unwrap();
    finish(dialog, step).await.0.value
}

/// Run a change or delete to its end: confirm a payee check, approve the
/// TAN.
async fn complete<T: jobs::JobValue + std::fmt::Debug>(
    dialog: &mut Dialog,
    mut step: Step<T>,
) -> T {
    loop {
        step = match step {
            Step::NeedVopConfirmation(_, r) => dialog.confirm_vop(r).await.unwrap(),
            Step::VopPending(_, r) => dialog.poll(r).await.unwrap(),
            other => return finish(dialog, other).await.0.value,
        };
    }
}

fn standing_rules(dialog: &Dialog) -> jobs::StandingOrderRules {
    dialog.capabilities(&[]).standing_orders.clone().unwrap()
}

/// An amount change at DKB: HKVPP + HKCDN + HKTAN, the listed details
/// (DKB's first-date element, the next execution, sent back as listed), a
/// pain.001 with 1999-01-01; the next listing shows the new amount and the
/// same schedule.
#[tokio::test]
async fn dkb_changes_a_standing_order_amount() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let order = standing(&mut dialog, &m).await.orders[0].clone();
    let mut edit = order.edit();
    edit.payment.amount = Decimal::new(101, 2);
    edit.check(&standing_rules(&dialog), TESTBANK_TODAY)
        .unwrap();
    let step = jobs::change_standing_order(&mut dialog, &edit)
        .await
        .unwrap();
    let (done, tans) = finish(&mut dialog, step).await;
    assert!(tans > 0, "HIPINS J");
    assert_eq!(done.value.order_id, *order.order_id.as_ref().unwrap());
    assert_eq!(done.value.status, OrderStatus::Executed);
    assert!(
        done.value.payee_check.as_ref().unwrap().payees.is_empty(),
        "3091, no result"
    );

    let wire = request_with(&handle, "HKCDN");
    assert!(wire.contains("HKVPP"), "{wire}");
    assert!(
        wire.contains("+20260715:M:1:15'"),
        "the listed details: {wire}"
    );
    assert!(wire.contains("<Dt>1999-01-01</Dt>"), "{wire}");

    let again = standing(&mut dialog, &m).await;
    let changed = &again.orders[0];
    assert_eq!(changed.payment.amount, Decimal::new(101, 2));
    assert_eq!(changed.schedule, order.schedule);
    assert_eq!(changed.payment.purpose, order.payment.purpose);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// Checked before contact, against DKB's HICDNS (payee not changeable,
/// lead 0–30 days, months 1, 2, 3, 6, 12, days 1–30): only what the edit
/// changes. A weekly order (DKB offers no weekly intervals) can still
/// change its amount; a last date years ahead is not held to the lead
/// time.
#[tokio::test]
async fn standing_change_is_checked_before_sending() {
    use fints_client::jobs::ChangeableFields;
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let rules = standing_rules(&dialog);
    let listing = standing(&mut dialog, &m).await;
    let (monthly, weekly) = (&listing.orders[0], &listing.orders[1]);
    let today = TESTBANK_TODAY;
    let refused = |edit: &jobs::StandingOrderEdit| {
        let e = edit.check(&rules, today).unwrap_err();
        (e.field, e.reason)
    };

    let editable = monthly.editable(&rules);
    assert!(editable.amount && editable.purpose && !editable.payee_account && !editable.payee_name);
    let mut locked = monthly.clone();
    locked.changeable = Some(false);
    assert_eq!(locked.editable(&rules), ChangeableFields::default());
    assert_eq!(
        refused(&locked.edit()),
        (TransferField::OrderId, InvalidReason::NotChangeable)
    );

    let mut e = monthly.edit();
    e.payment.payee_iban = iban_de("87654321", "0000000044");
    assert_eq!(
        refused(&e),
        (TransferField::PayeeIban, InvalidReason::NotChangeable)
    );
    let mut e = monthly.edit();
    e.payment.payee_name = "Anna Muster".into();
    assert_eq!(
        refused(&e),
        (TransferField::PayeeName, InvalidReason::NotChangeable)
    );

    let mut e = monthly.edit();
    e.schedule.every = Interval::Months(4);
    assert_eq!(
        refused(&e),
        (TransferField::Schedule, InvalidReason::NotOffered)
    );
    let mut e = monthly.edit();
    e.schedule.day = ExecutionDay::Ultimo;
    assert_eq!(
        refused(&e),
        (TransferField::Schedule, InvalidReason::NotOffered)
    );
    let mut e = monthly.edit();
    e.schedule.day = ExecutionDay::Weekday(jiff::civil::Weekday::Monday);
    assert_eq!(
        refused(&e),
        (TransferField::Schedule, InvalidReason::OffSchedule)
    );
    // The first date must be an execution day of the schedule (Messages
    // D, "Erstmals ausführen am") once the edit touches day or interval.
    let mut e = monthly.edit();
    e.schedule.every = Interval::Months(3);
    e.schedule.day = ExecutionDay::Day(1);
    assert_eq!(
        refused(&e),
        (TransferField::FirstExecution, InvalidReason::OffSchedule)
    );
    e.schedule.first = date(2026, 7, 1);
    assert!(e.check(&rules, today).is_ok());

    let mut e = monthly.edit();
    e.schedule.first = date(2026, 9, 15);
    assert_eq!(
        refused(&e),
        (
            TransferField::FirstExecution,
            InvalidReason::OutsideLeadTime
        )
    );
    let mut e = monthly.edit();
    e.schedule.first = date(2026, 7, 1);
    assert_eq!(
        refused(&e),
        (TransferField::FirstExecution, InvalidReason::OffSchedule)
    );
    e.schedule.first = date(2026, 6, 15);
    assert!(e.check(&rules, today).is_ok());

    let mut e = monthly.edit();
    e.schedule.last = Some(date(2028, 12, 15));
    assert!(
        e.check(&rules, today).is_ok(),
        "no lead time on the last date"
    );
    let mut e = monthly.edit();
    e.schedule.last = Some(date(2026, 6, 1));
    assert_eq!(
        refused(&e),
        (TransferField::LastExecution, InvalidReason::OffSchedule)
    );

    let mut e = weekly.edit();
    e.payment.amount = Decimal::new(300, 2);
    assert!(
        e.check(&rules, today).is_ok(),
        "the listed weekly interval is the bank's"
    );

    let mut no_id = monthly.clone();
    no_id.order_id = None;
    assert_eq!(
        refused(&no_id.edit()),
        (TransferField::OrderId, InvalidReason::Missing)
    );
    assert_eq!(
        no_id.check_delete(&rules).unwrap_err().reason,
        InvalidReason::Missing
    );

    let mut e = monthly.edit();
    e.payment.payee_name = "Anna Muster".into();
    let err = jobs::change_standing_order(&mut dialog, &e)
        .await
        .unwrap_err();
    assert!(matches!(err, FinTSError::InvalidTransfer(_)), "{err:?}");
    assert_eq!(orders_sent(&handle, "HKCDN"), 0);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A schedule change of the weekly order at a bank that lets everything
/// change (HICDNS with weekly intervals): the bank gives a new order ID;
/// the listing shows the new schedule under it.
#[tokio::test]
async fn standing_schedule_change_with_a_new_order_id() {
    let m = with_standing(dkb_with_payee(), |s| {
        s.new_order_id_on_change = true;
        s.first_is_next = false;
        for p in s.params.iter_mut().filter(|(c, _, _)| *c == "HICDNS") {
            p.2 = "1+1+0+0:0:30:J:J:J:J:J:J:J:J:J:0102030612:010203040506070809101112131415161718192021222324252627282930:0102:12345";
        }
    });
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let weekly = standing(&mut dialog, &m).await.orders[1].clone();
    let mut edit = weekly.edit();
    edit.schedule.every = Interval::Weeks(1);
    edit.schedule.day = ExecutionDay::Weekday(jiff::civil::Weekday::Monday);
    edit.schedule.last = None;
    let step = jobs::change_standing_order(&mut dialog, &edit)
        .await
        .unwrap();
    let changed = complete(&mut dialog, step).await;
    let old = weekly.order_id.clone().unwrap();
    assert_eq!(changed.order_id, format!("{old}-1"));
    assert_eq!(changed.previous_order_id.as_deref(), Some(old.as_str()));
    assert!(request_with(&handle, "HKCDN").contains("+20260601:W:1:1'"));

    let again = standing(&mut dialog, &m).await;
    let order = again
        .orders
        .iter()
        .find(|o| o.order_id.as_deref() == Some(changed.order_id.as_str()))
        .unwrap();
    assert_eq!(order.schedule.every, Interval::Weeks(1));
    assert_eq!(order.schedule.last, None);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// HKCDL with the listed details, without order data (HICDLS `N`, both
/// banks) and with it (`J`); the order is gone from the next listing; a
/// second delete is the bank's 9210 and the dialog goes on.
#[tokio::test]
async fn delete_standing_order_without_and_with_order_data() {
    for data_required in [false, true] {
        let m = with_standing(dkb_with_payee(), |s| {
            if data_required {
                for p in s.params.iter_mut().filter(|(c, _, _)| *c == "HICDLS") {
                    p.2 = "1+1+0+1:30:N:J";
                }
            }
        });
        let handle = TestBank::new(m).handle();
        let m = handle.model();
        let mut dialog = open(&handle).await;
        let order = standing(&mut dialog, &m).await.orders[0].clone();
        order.check_delete(&standing_rules(&dialog)).unwrap();
        let step = jobs::delete_standing_order(&mut dialog, &order)
            .await
            .unwrap();
        let deleted = complete(&mut dialog, step).await;
        assert_eq!(deleted.order_id, *order.order_id.as_ref().unwrap());
        assert_eq!(deleted.status, OrderStatus::Executed);

        let wire = request_with(&handle, "HKCDL");
        assert!(!wire.contains("HKVPP"), "{wire}");
        assert!(wire.contains(":M:1:15'"), "{wire}");
        assert_eq!(wire.contains("pain.001.001.09"), data_required, "{wire}");
        let left = standing(&mut dialog, &m).await;
        assert_eq!(left.orders.len(), 1);
        assert_ne!(left.orders[0].order_id, order.order_id);

        let err = jobs::delete_standing_order(&mut dialog, &order)
            .await
            .unwrap_err();
        let FinTSError::Bank(e) = &err else {
            panic!("{err:?}")
        };
        assert_eq!(e.code().code.as_str(), "9210", "{e}");
        assert!(matches!(dialog.phase(), Phase::Open));
        dialog.end().await.unwrap();
        handle.assert_clean();
    }
}

/// A lost answer to HKCDL is `OrderOutcomeUnknown` naming HKCDL; a change
/// paused at its TAN freezes and thaws as an order-change ticket.
#[tokio::test]
async fn standing_delete_outcome_unknown_and_change_across_freeze() {
    let handle = TestBank::new(dkb_deletes_with_tan())
        .tamper_clear(|req, segments| {
            if !req.has("HKCDL") {
                return segments;
            }
            segments
                .into_iter()
                .map(|s| {
                    if s.starts_with(b"HITAN:") {
                        b"HITAN:5:7:4+X?:Y:Z+1:2:3+9+9+9+9+9'".to_vec()
                    } else {
                        s
                    }
                })
                .collect()
        })
        .handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let order = standing(&mut dialog, &m).await.orders[0].clone();
    let err = jobs::delete_standing_order(&mut dialog, &order)
        .await
        .unwrap_err();
    let FinTSError::OrderOutcomeUnknown { order: code, .. } = &err else {
        panic!("{err:?}")
    };
    assert_eq!(code.as_str(), "HKCDL");

    let mut edit = order.edit();
    edit.payment.purpose = "Geaendert".into();
    let step = jobs::change_standing_order(&mut dialog, &edit)
        .await
        .unwrap();
    assert!(matches!(step, Step::NeedTan(..)), "{step:?}");
    let json = dialog.freeze().unwrap().to_json().unwrap();
    let paused = PausedDialog::from_json(&json).unwrap();
    let Some(AnyResume::OrderChange(resume)) = paused.pending() else {
        panic!("an order-change ticket")
    };
    let mut dialog = Dialog::thaw(paused, &client(&handle), &creds(&m)).unwrap();
    let step = dialog.poll(resume).await.unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    assert_eq!(done.value.status, OrderStatus::Executed);
    let again = standing(&mut dialog, &m).await;
    assert_eq!(again.orders[0].payment.purpose, "Geaendert");
    dialog.end().await.unwrap();
}

/// The standing-order change and delete jobs in the capabilities.
#[tokio::test]
async fn capabilities_report_standing_change_and_delete() {
    let handle = TestBank::new(profiles::dkb()).handle();
    let dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    for job in [JobKind::ChangeStandingOrder, JobKind::DeleteStandingOrder] {
        let c = caps.accounts[0].job(job).unwrap();
        assert!(
            matches!(c.support, Support::Available { version: 1, .. }),
            "{job:?}"
        );
        assert_eq!(c.tan_required, Some(true), "{job:?}");
    }
}

// ── Creating scheduled transfers (design 4.6) ───────────────────────────

fn new_scheduled(m: &BankModel) -> NewScheduledTransfer {
    NewScheduledTransfer {
        transfer: Transfer {
            from: account(m),
            debtor_name: None,
            payee_name: "Anna Beispiel".into(),
            payee_iban: iban_de("87654321", "0000000042"),
            payee_bic: None,
            amount: Decimal::new(123, 2),
            purpose: "Neuer Auftrag".into(),
            end_to_end_id: Some("NEU-1".into()),
            instant: Instant::No,
        },
        execution_date: date(2026, 7, 20),
    }
}

/// comdirect with the jobs allowed on its first account (a current
/// account, whose UPD was never recorded) and the payee registered.
fn comdirect_with_payee() -> BankModel {
    let mut m = profiles::comdirect();
    m.accounts[0]
        .allowed_jobs
        .extend(["HKCSB", "HKCSE", "HKCDB", "HKCDE"]);
    let payees = &mut m.payments.as_mut().unwrap().payees;
    payees.push(Payee::new(
        &iban_de("87654321", "0000000042"),
        "Anna Beispiel",
    ));
    m
}

/// DKB: HKVPP + HKCSE + HKTAN with the date in the pain.001, the payee
/// check result and the order ID in the value; then the order is listed
/// under that ID and deleted.
#[tokio::test]
async fn create_list_and_delete_a_scheduled_transfer() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let order = new_scheduled(&m);
    let step = jobs::create_scheduled_transfer(&mut dialog, &order)
        .await
        .unwrap();
    let (done, tans) = finish(&mut dialog, step).await;
    assert!(tans > 0, "HIPINS J");
    let created = done.value;
    let id = created.order_id.clone().expect("HICSE names the order");
    assert_eq!(created.end_to_end_id, "NEU-1");
    assert_eq!(created.status, OrderStatus::Executed);
    let check = created.payee_check.unwrap();
    assert!(check.all_match() && check.payees.len() == 1, "{check:?}");

    let wire = request_with(&handle, "HKCSE");
    assert!(wire.contains("HKVPP"), "{wire}");
    assert!(wire.contains("HKCSE"), "{wire}");
    assert!(wire.contains("pain.001.001.09"), "{wire}");
    assert!(wire.contains("<Dt>2026-07-20</Dt>"), "{wire}");
    let paid = handle.payments();
    assert_eq!(paid.len(), 1);
    assert_eq!(
        (paid[0].order, paid[0].execution_date, paid[0].instant),
        ("HKCSE", Some(date(2026, 7, 20)), false)
    );

    let listing = scheduled(&mut dialog, &m).await;
    assert_eq!(listing.orders.len(), 2);
    let listed = listing
        .orders
        .iter()
        .find(|o| o.order_id.as_ref() == Some(&id))
        .unwrap();
    assert_eq!(listed.execution_date, date(2026, 7, 20));
    assert_eq!(listed.payment.amount, Decimal::new(123, 2));
    assert_eq!(listed.payment.purpose, "Neuer Auftrag");

    let step = jobs::delete_scheduled_transfer(&mut dialog, listed)
        .await
        .unwrap();
    finish(&mut dialog, step).await;
    let left = scheduled(&mut dialog, &m).await.orders;
    assert!(left.iter().all(|o| o.order_id.as_ref() != Some(&id)));
    assert_eq!(left.len(), 1);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// comdirect: its pain.001.003.03 (a plain date) and a typed TAN. The bank
/// confirms without an order ID; the order is in the listing.
#[tokio::test]
async fn comdirect_creates_a_scheduled_transfer_without_an_order_id() {
    let m = with_standing(comdirect_with_payee(), |s| s.no_order_id_on_create = true);
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    // `Prefer` goes out as a standard transfer.
    let mut order = new_scheduled(&m);
    order.transfer.instant = Instant::Prefer;
    let step = jobs::create_scheduled_transfer(&mut dialog, &order)
        .await
        .unwrap();
    let (done, tans) = finish(&mut dialog, step).await;
    assert_eq!(tans, 1);
    assert_eq!(done.value.order_id, None);
    assert!(done.value.payee_check.is_some());
    let wire = request_with(&handle, "HKCSE");
    assert!(wire.contains("pain.001.003.03"), "{wire}");
    assert!(
        wire.contains("<ReqdExctnDt>2026-07-20</ReqdExctnDt>"),
        "{wire}"
    );
    let listing = scheduled(&mut dialog, &m).await;
    assert!(
        listing
            .orders
            .iter()
            .any(|o| o.payment.purpose == "Neuer Auftrag" && o.order_id.is_some())
    );
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A bank that lists the new order only from the next dialog on.
#[tokio::test]
async fn a_created_order_listed_only_in_the_next_dialog() {
    let m = with_standing(dkb_with_payee(), |s| s.created_listed_later = true);
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let step = jobs::create_scheduled_transfer(&mut dialog, &new_scheduled(&m))
        .await
        .unwrap();
    finish(&mut dialog, step).await;
    assert_eq!(scheduled(&mut dialog, &m).await.orders.len(), 1);
    dialog.end().await.unwrap();
    let mut dialog = open(&handle).await;
    assert_eq!(scheduled(&mut dialog, &m).await.orders.len(), 2);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A close match pauses for the user before any TAN; the pause and the TAN
/// each freeze and thaw as an order-create ticket, and the order goes in
/// once.
#[tokio::test]
async fn create_with_a_close_match_across_freeze_and_thaw() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let thaw = |dialog: Dialog| {
        let json = dialog.freeze().unwrap().to_json().unwrap();
        let paused = PausedDialog::from_json(&json).unwrap();
        let Some(AnyResume::OrderCreate(resume)) = paused.pending() else {
            panic!("an order-create ticket")
        };
        let dialog = Dialog::thaw(paused, &client(&handle), &creds(&m)).unwrap();
        (dialog, resume)
    };
    let mut dialog = open(&handle).await;
    let mut order = new_scheduled(&m);
    order.transfer.payee_name = "Anna Beispel".into();
    let step = jobs::create_scheduled_transfer(&mut dialog, &order)
        .await
        .unwrap();
    let Step::NeedVopConfirmation(confirmation, _) = step else {
        panic!("a payee check confirmation: {step:?}")
    };
    assert!(!confirmation.result.all_match());
    assert!(handle.payments().is_empty());

    let (mut dialog, resume) = thaw(dialog);
    let step = dialog.confirm_vop(resume).await.unwrap();
    assert!(matches!(step, Step::NeedTan(..)), "{step:?}");
    let (mut dialog, resume) = thaw(dialog);
    let step = dialog.poll(resume).await.unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    assert!(!done.value.payee_check.unwrap().all_match());
    assert_eq!(handle.payments().len(), 1);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// Checked before contact: a date outside HICSES (both ends), a transfer
/// rule, an instant order; a bank without HKCSE. No HKCSE is sent.
#[tokio::test]
async fn create_is_checked_before_sending() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let rules = dialog.capabilities(&[]).scheduled_transfers.unwrap();
    assert_eq!(rules.create, Some(LeadDays { min: 1, max: 360 }));
    let good = new_scheduled(&m);
    let on = |days: i64| {
        let mut o = good.clone();
        o.execution_date = TESTBANK_TODAY + jiff::Span::new().days(days);
        o
    };
    for days in [1, 360] {
        assert!(on(days).check(&rules, TESTBANK_TODAY, Some("X")).is_ok());
    }
    let mut no_amount = good.clone();
    no_amount.transfer.amount = Decimal::ZERO;
    let mut instant = good.clone();
    instant.transfer.instant = Instant::Require;
    use InvalidReason as R;
    use TransferField as F;
    for (order, field, reason) in [
        (on(0), F::ExecutionDate, R::OutsideLeadTime),
        (on(361), F::ExecutionDate, R::OutsideLeadTime),
        (no_amount, F::Amount, R::NotPositive),
        (instant, F::Instant, R::NotOffered),
    ] {
        let err = jobs::create_scheduled_transfer(&mut dialog, &order)
            .await
            .unwrap_err();
        let FinTSError::InvalidTransfer(e) = err else {
            panic!("{err:?}")
        };
        assert_eq!((e.field, e.reason), (field, reason));
    }
    assert_eq!(orders_sent(&handle, "HKCSE"), 0);
    dialog.end().await.unwrap();

    let mut m = with_standing(dkb_with_payee(), |s| s.params.retain(|p| p.0 != "HICSES"));
    m.jobs.remove("HKCSE");
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    let job = caps.accounts[0]
        .job(JobKind::CreateScheduledTransfer)
        .unwrap();
    assert_eq!(job.support, Support::NotOffered);
    let rules = caps.scheduled_transfers.unwrap();
    assert_eq!(rules.create, None);
    let order = new_scheduled(&m);
    assert_eq!(
        order
            .check(&rules, TESTBANK_TODAY, None)
            .unwrap_err()
            .reason,
        R::NotOffered
    );
    let err = jobs::create_scheduled_transfer(&mut dialog, &order)
        .await
        .unwrap_err();
    assert!(matches!(err, FinTSError::VersionMismatch(_)), "{err:?}");
    assert_eq!(orders_sent(&handle, "HKCSE"), 0);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// The answer to the TAN is cut: the bank holds the order, the client says
/// the outcome is unknown, with the IDs the bank holds, and sends nothing
/// again. The same when the answer to the order itself is cut.
#[tokio::test]
async fn cut_wire_after_a_create_is_an_unknown_outcome() {
    for at_tan in [true, false] {
        let http = TestBank::new(comdirect_with_payee())
            .fault(
                move |r| {
                    if at_tan {
                        r.has("HKTAN") && !r.has("HKCSE") && !r.has("HKIDN")
                    } else {
                        r.has("HKCSE")
                    }
                },
                Fault::CutWire(60),
            )
            .serve()
            .await;
        let handle = http.handle();
        let m = handle.model();
        let client = http
            .client(&ProductId::new("TEST-123"))
            .with_now(TESTBANK_NOW);
        let mut dialog = open_with(&client, handle).await;
        let mut result = jobs::create_scheduled_transfer(&mut dialog, &new_scheduled(&m)).await;
        if at_tan {
            let Ok(Step::NeedTan(_, resume)) = result else {
                panic!("{result:?}")
            };
            result = dialog.submit_tan(resume, "123456").await;
        }
        let err = result.unwrap_err();
        let FinTSError::PaymentOutcomeUnknown {
            end_to_end_id,
            message_id,
        } = &err
        else {
            panic!("{err:?}")
        };
        assert_eq!(end_to_end_id, "NEU-1");
        assert_eq!(orders_sent(handle, "HKCSE"), 1, "never sent again");
        let held = handle.payments();
        assert_eq!(held.len(), usize::from(at_tan));
        assert!(held.iter().all(|p| p.msg_id == *message_id));
    }
}

/// HKCSE in the capabilities: support, UPD and TAN per profile.
#[tokio::test]
async fn capabilities_report_create() {
    for (m, upd) in [
        (profiles::dkb(), Allowance::Yes),
        (profiles::comdirect(), Allowance::No),
    ] {
        let handle = TestBank::new(m).handle();
        let dialog = open(&handle).await;
        let caps = dialog.capabilities(&[]);
        let c = caps.accounts[0]
            .job(JobKind::CreateScheduledTransfer)
            .unwrap();
        assert!(matches!(
            c.support,
            Support::Available {
                code: "HKCSE",
                version: 1,
                ..
            }
        ));
        assert_eq!((c.upd, c.tan_required), (upd, Some(true)));
    }
}

// ── Creating standing orders (design 4.6) ───────────────────────────────

/// Monthly on the 1st from 2026-07-01, no end.
fn new_standing(m: &BankModel) -> NewStandingOrder {
    let scheduled = new_scheduled(m);
    NewStandingOrder {
        transfer: scheduled.transfer,
        schedule: Schedule {
            first: date(2026, 7, 1),
            last: None,
            every: Interval::Months(1),
            day: ExecutionDay::Day(1),
        },
    }
}

/// DKB: HKVPP + HKCDE + HKTAN with the schedule in the details and
/// 1999-01-01 in the pain.001; the order is listed under the ID HICDE
/// names and deleted. Without an end and with a last date.
#[tokio::test]
async fn create_list_and_delete_a_standing_order() {
    for last in [None, Some(date(2027, 6, 1))] {
        let handle = TestBank::new(dkb_with_payee()).handle();
        let m = handle.model();
        let mut dialog = open(&handle).await;
        let mut order = new_standing(&m);
        order.schedule.last = last;
        let before = standing(&mut dialog, &m).await.orders.len();
        let step = jobs::create_standing_order(&mut dialog, &order)
            .await
            .unwrap();
        let (done, tans) = finish(&mut dialog, step).await;
        assert!(tans > 0, "HIPINS J");
        let created = done.value;
        let id = created.order_id.clone().expect("HICDE names the order");
        assert_eq!(created.end_to_end_id, "NEU-1");
        assert_eq!(created.status, OrderStatus::Executed);
        let check = created.payee_check.unwrap();
        assert!(check.all_match() && check.payees.len() == 1, "{check:?}");

        let wire = request_with(&handle, "HKCDE");
        assert!(wire.contains("HKVPP"), "{wire}");
        let details = match last {
            None => "+20260701:M:1:1'",
            Some(_) => "+20260701:M:1:1:20270601'",
        };
        assert!(wire.contains(details), "{wire}");
        assert!(wire.contains("<Dt>1999-01-01</Dt>"), "{wire}");
        assert_eq!(handle.payments()[0].order, "HKCDE");

        let listing = standing(&mut dialog, &m).await;
        assert_eq!(listing.orders.len(), before + 1);
        let listed = listing
            .orders
            .iter()
            .find(|o| o.order_id.as_ref() == Some(&id))
            .unwrap();
        assert_eq!(listed.schedule, order.schedule);
        assert_eq!(listed.payment.amount, Decimal::new(123, 2));
        assert_eq!(listed.payment.purpose, "Neuer Auftrag");

        let step = jobs::delete_standing_order(&mut dialog, listed)
            .await
            .unwrap();
        finish(&mut dialog, step).await;
        let left = standing(&mut dialog, &m).await.orders;
        assert_eq!(left.len(), before);
        assert!(left.iter().all(|o| o.order_id.as_ref() != Some(&id)));
        dialog.end().await.unwrap();
        handle.assert_clean();
    }
}

/// comdirect: a weekly order in pain.001.003.03 with a typed TAN, confirmed
/// without an order ID.
#[tokio::test]
async fn comdirect_creates_a_weekly_standing_order_without_an_order_id() {
    let m = with_standing(comdirect_with_payee(), |s| s.no_order_id_on_create = true);
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let mut order = new_standing(&m);
    // 2026-07-06 is a Monday.
    order.schedule = Schedule {
        first: date(2026, 7, 6),
        last: None,
        every: Interval::Weeks(1),
        day: ExecutionDay::Weekday(Weekday::Monday),
    };
    let step = jobs::create_standing_order(&mut dialog, &order)
        .await
        .unwrap();
    let (done, tans) = finish(&mut dialog, step).await;
    assert_eq!(tans, 1);
    assert_eq!(done.value.order_id, None);
    let wire = request_with(&handle, "HKCDE");
    assert!(wire.contains("pain.001.003.03"), "{wire}");
    assert!(wire.contains("+20260706:W:1:1'"), "{wire}");
    assert_eq!(handle.payments().len(), 1);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A bank that lists the new standing order only from the next dialog on.
#[tokio::test]
async fn a_created_standing_order_listed_only_in_the_next_dialog() {
    let m = with_standing(dkb_with_payee(), |s| s.created_listed_later = true);
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let before = standing(&mut dialog, &m).await.orders.len();
    let step = jobs::create_standing_order(&mut dialog, &new_standing(&m))
        .await
        .unwrap();
    finish(&mut dialog, step).await;
    assert_eq!(standing(&mut dialog, &m).await.orders.len(), before);
    dialog.end().await.unwrap();
    let mut dialog = open(&handle).await;
    assert_eq!(standing(&mut dialog, &m).await.orders.len(), before + 1);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// A close match pauses for the user before any TAN; the pause and the TAN
/// each freeze and thaw as an order-create ticket.
#[tokio::test]
async fn create_standing_with_a_close_match_across_freeze_and_thaw() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let thaw = |dialog: Dialog| {
        let json = dialog.freeze().unwrap().to_json().unwrap();
        let paused = PausedDialog::from_json(&json).unwrap();
        let Some(AnyResume::OrderCreate(resume)) = paused.pending() else {
            panic!("an order-create ticket")
        };
        let dialog = Dialog::thaw(paused, &client(&handle), &creds(&m)).unwrap();
        (dialog, resume)
    };
    let mut dialog = open(&handle).await;
    let mut order = new_standing(&m);
    order.transfer.payee_name = "Anna Beispel".into();
    let step = jobs::create_standing_order(&mut dialog, &order)
        .await
        .unwrap();
    let Step::NeedVopConfirmation(confirmation, _) = step else {
        panic!("a payee check confirmation: {step:?}")
    };
    assert!(!confirmation.result.all_match());
    assert!(handle.payments().is_empty());

    let (mut dialog, resume) = thaw(dialog);
    let step = dialog.confirm_vop(resume).await.unwrap();
    assert!(matches!(step, Step::NeedTan(..)), "{step:?}");
    let (mut dialog, resume) = thaw(dialog);
    let step = dialog.poll(resume).await.unwrap();
    let (done, _) = finish(&mut dialog, step).await;
    assert!(!done.value.payee_check.unwrap().all_match());
    assert_eq!(handle.payments().len(), 1);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// Checked before contact, against DKB's HICDES (lead 1–30 days, months 1,
/// 2, 3, 6, 12, days 1–30, no weekly orders); a bank without HKCDE. No
/// HKCDE is sent.
#[tokio::test]
async fn standing_create_is_checked_before_sending() {
    let handle = TestBank::new(dkb_with_payee()).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let rules = standing_rules(&dialog);
    let create = rules.create.clone().unwrap();
    assert_eq!(create.lead_days, LeadDays { min: 1, max: 30 });
    let good = new_standing(&m);
    let with = |first: jiff::civil::Date, every: Interval, day: ExecutionDay| {
        let mut o = good.clone();
        o.schedule = Schedule {
            first,
            last: None,
            every,
            day,
        };
        o
    };
    let monthly = Interval::Months(1);
    let day = ExecutionDay::Day;
    // Both ends of the lead time.
    for (first, d) in [(date(2026, 6, 16), 16), (date(2026, 7, 15), 15)] {
        let order = with(first, monthly, day(d));
        assert!(order.check(&rules, TESTBANK_TODAY, Some("X")).is_ok());
    }
    let mut ends_early = good.clone();
    ends_early.schedule.last = Some(date(2026, 6, 30));
    let mut instant = good.clone();
    instant.transfer.instant = Instant::Require;
    let mut no_amount = good.clone();
    no_amount.transfer.amount = Decimal::ZERO;
    let first = good.schedule.first;
    use InvalidReason as R;
    use TransferField as F;
    for (order, field, reason) in [
        (
            with(date(2026, 6, 15), monthly, day(15)),
            F::FirstExecution,
            R::OutsideLeadTime,
        ),
        (
            with(date(2026, 7, 16), monthly, day(16)),
            F::FirstExecution,
            R::OutsideLeadTime,
        ),
        (
            with(first, Interval::Months(4), day(1)),
            F::Schedule,
            R::NotOffered,
        ),
        (
            with(date(2026, 6, 30), monthly, ExecutionDay::Ultimo),
            F::Schedule,
            R::NotOffered,
        ),
        (
            with(
                date(2026, 7, 6),
                Interval::Weeks(1),
                ExecutionDay::Weekday(Weekday::Monday),
            ),
            F::Schedule,
            R::NotOffered,
        ),
        (
            with(first, monthly, ExecutionDay::Weekday(Weekday::Monday)),
            F::Schedule,
            R::OffSchedule,
        ),
        (
            with(first, monthly, day(2)),
            F::FirstExecution,
            R::OffSchedule,
        ),
        (ends_early, F::LastExecution, R::OffSchedule),
        (instant, F::Instant, R::NotOffered),
        (no_amount, F::Amount, R::NotPositive),
    ] {
        let err = jobs::create_standing_order(&mut dialog, &order)
            .await
            .unwrap_err();
        let FinTSError::InvalidTransfer(e) = err else {
            panic!("{err:?}")
        };
        assert_eq!((e.field, e.reason), (field, reason), "{:?}", order.schedule);
    }
    assert_eq!(orders_sent(&handle, "HKCDE"), 0);
    dialog.end().await.unwrap();

    let mut m = with_standing(dkb_with_payee(), |s| s.params.retain(|p| p.0 != "HICDES"));
    m.jobs.remove("HKCDE");
    let handle = TestBank::new(m).handle();
    let m = handle.model();
    let mut dialog = open(&handle).await;
    let caps = dialog.capabilities(&[]);
    let job = caps.accounts[0].job(JobKind::CreateStandingOrder).unwrap();
    assert_eq!(job.support, Support::NotOffered);
    let rules = standing_rules(&dialog);
    assert_eq!(rules.create, None);
    let order = new_standing(&m);
    let e = order.check(&rules, TESTBANK_TODAY, None).unwrap_err();
    assert_eq!((e.field, e.reason), (F::Schedule, R::NotOffered));
    let err = jobs::create_standing_order(&mut dialog, &order)
        .await
        .unwrap_err();
    assert!(matches!(err, FinTSError::VersionMismatch(_)), "{err:?}");
    assert_eq!(orders_sent(&handle, "HKCDE"), 0);
    dialog.end().await.unwrap();
    handle.assert_clean();
}

/// The answer to the TAN or to the order itself is cut: the outcome is
/// unknown, and HKCDE is not sent again.
#[tokio::test]
async fn cut_wire_after_a_standing_create_is_an_unknown_outcome() {
    for at_tan in [true, false] {
        let http = TestBank::new(comdirect_with_payee())
            .fault(
                move |r| {
                    if at_tan {
                        r.has("HKTAN") && !r.has("HKCDE") && !r.has("HKIDN")
                    } else {
                        r.has("HKCDE")
                    }
                },
                Fault::CutWire(60),
            )
            .serve()
            .await;
        let handle = http.handle();
        let m = handle.model();
        let client = http
            .client(&ProductId::new("TEST-123"))
            .with_now(TESTBANK_NOW);
        let mut dialog = open_with(&client, handle).await;
        let mut result = jobs::create_standing_order(&mut dialog, &new_standing(&m)).await;
        if at_tan {
            let Ok(Step::NeedTan(_, resume)) = result else {
                panic!("{result:?}")
            };
            result = dialog.submit_tan(resume, "123456").await;
        }
        let err = result.unwrap_err();
        let FinTSError::PaymentOutcomeUnknown {
            end_to_end_id,
            message_id,
        } = &err
        else {
            panic!("{err:?}")
        };
        assert_eq!(end_to_end_id, "NEU-1");
        assert_eq!(orders_sent(handle, "HKCDE"), 1, "never sent again");
        let held = handle.payments();
        assert_eq!(held.len(), usize::from(at_tan));
        assert!(held.iter().all(|p| p.msg_id == *message_id));
    }
}

/// HKCDE in the capabilities: support, UPD and TAN, and the rules of both
/// recorded banks.
#[tokio::test]
async fn capabilities_report_standing_create() {
    for (m, upd) in [
        (profiles::dkb(), Allowance::Yes),
        (profiles::comdirect(), Allowance::No),
    ] {
        let handle = TestBank::new(m).handle();
        let dialog = open(&handle).await;
        let caps = dialog.capabilities(&[]);
        let c = caps.accounts[0].job(JobKind::CreateStandingOrder).unwrap();
        assert!(matches!(
            c.support,
            Support::Available {
                code: "HKCDE",
                version: 1,
                ..
            }
        ));
        assert_eq!((c.upd, c.tan_required), (upd, Some(true)));
        assert!(standing_rules(&dialog).create.is_some());
    }
}
