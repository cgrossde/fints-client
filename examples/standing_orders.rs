//! Lists the standing orders and scheduled transfers at a real bank, or
//! creates, changes or deletes one of them, and records the dialog as a masked
//! trace. A human runs this, through `scripts/try-bank.sh <BLZ>
//! --standing-orders [--create | --change | --delete]`; it contacts the
//! bank. Without `create`, `change` or `delete` it only reads.
//!
//! ```text
//! FINTS_BLZ=12030000 FINTS_USER=... FINTS_PIN=... FINTS_PRODUCT_ID=... \
//!   cargo run --features trace --example standing_orders -- \
//!   testbank/fixtures/replay/local/dkb-12030000.standing.trace.json [create|change|delete]
//! ```
//!
//! `FINTS_URL` overrides the bank's URL (e.g. the local `fints-testbank`).
//!
//! The run is `fints_client_testbank::replay::standing_run`, which the
//! replay test runs again on traces named `*.standing.trace.json`: login
//! (with its TAN), then for each account with an IBAN that is not a depot
//! and that the BPD offers a listing for, `jobs::standing_orders` and
//! `jobs::scheduled_transfers`, whatever the UPD says (whether a bank
//! answers a listing its UPD does not list is a question of
//! docs/standing-orders-design.md section 11). With more than one such
//! account it asks which to list: a bank that wants a TAN per listing
//! asks two per account. A rejected listing is printed and the run goes on.
//!
//! The orders are printed (payee, IBAN, amount, schedule, next date and
//! whether it was computed), then a block of facts without personal data
//! for the report.
//!
//! With `create` the run creates one REAL order; see `common/create.rs`.
//!
//! With `change` or `delete` the run logs in, asks for one account and
//! lists its orders in the same dialog, asks for one order by number
//! (`S1` a standing order, `T1` a scheduled transfer) and then:
//!
//! - **change:** asks for the new amount, purpose and date (the first
//!   execution of a standing order, the execution date of a scheduled
//!   transfer), each only where the bank lets it change; Enter keeps the
//!   listed value. An amount above 2.00 is refused unless
//!   `FINTS_ALLOW_AMOUNT` is set. The edit is checked before anything is
//!   sent (`StandingOrderEdit::check`, `ScheduledTransferEdit::check`).
//! - **delete:** checks that the bank lets the order be deleted.
//!
//! It shows what it will send and asks `[y/N]`, runs the job (payee check
//! and TAN as the bank asks), lists the account again and says, in the
//! facts block, what came back: status, codes, payee check, new order ID,
//! and whether the next listing shows the change (schedule, first date,
//! next execution) or the order gone. The trace is
//! `<bank>-<BLZ>-<time>.standing-change.trace.json` or `.standing-delete.trace.json`
//! (through `try-bank.sh`, one per run);
//! the replay test does not replay it. The trace is written as by `record_trace`: masked by the
//! library and searched before writing for the user ID, PIN, product ID,
//! every account identifier and holder name, and every listed payee name,
//! IBAN and purpose; if one is found nothing is written.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::sync::Arc;
use std::time::Duration;

use fints_client::jobs::{
    self, AccountInfo, BankClient, Capabilities, Completed, Credentials, Dialog, ExecutionDay,
    Interval, JobKind, Listing, OrderChanged, OrderDeleted, PayeeOutcome, Schedule,
    ScheduledTransfer, StandingOrder, Step, Support, TanChallenge, VopResult,
};
use fints_client::trace::outcome_label;
use fints_client::transport::HttpTransport;
use fints_client::{
    Account, Allowance, BankConfig, FinTSError, Notice, Pin, ProductId, SessionState, UserId,
};
use fints_client_testbank::replay::{
    RunError, RunEvent, RunOptions, StandingAccount, StandingReport, standing_run,
};
use jiff::civil::Date;
use rust_decimal::Decimal;

mod common;
use common::{recorder, review_unknown};
#[path = "common/drive.rs"]
mod drive;
use drive::{ask, contains_value, drive};
#[path = "common/create.rs"]
mod create;

/// Largest amount of a change without `FINTS_ALLOW_AMOUNT`.
const CAP: Decimal = Decimal::from_parts(200, 0, 0, false, 2);

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn env(name: &str) -> Res<String> {
    std::env::var(name).map_err(|_| format!("set {name}").into())
}

fn read_line() -> String {
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line.trim().to_string()
}

fn on_event(event: RunEvent) {
    match event {
        RunEvent::AwaitingConfirmation { challenge } => {
            println!("Confirm in your banking app: {challenge}")
        }
        RunEvent::StillPending { poll } => println!("  still pending (poll {poll})"),
        RunEvent::Confirmed => println!("  confirmed"),
    }
}

fn typed_tan(challenge: &TanChallenge) -> String {
    print!("{}\nTAN: ", challenge.challenge);
    read_line()
}

fn wait_for_user(_: &TanChallenge) {
    print!("Confirmed in the app? Press Enter to ask the bank: ");
    read_line();
}

/// The accounts to list: all by default, or the numbers typed.
fn choose(candidates: &[(usize, &AccountInfo)]) -> Vec<usize> {
    let all = candidates.iter().map(|(p, _)| *p).collect();
    if candidates.len() <= 1 || !std::io::stdin().is_terminal() {
        return all;
    }
    println!("\nAccounts with a listing (a bank that asks a TAN per listing asks two each):");
    for (n, (_, info)) in candidates.iter().enumerate() {
        println!(
            "  {}) {}  {}",
            n + 1,
            short_iban(info),
            info.product_name.as_deref().unwrap_or("")
        );
    }
    loop {
        print!("List which (numbers, comma-separated; Enter for all)? ");
        let answer = read_line();
        if answer.is_empty() {
            return all;
        }
        let picked: Option<Vec<usize>> = answer
            .split(',')
            .map(|n| {
                n.trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| candidates.get(n.checked_sub(1)?))
                    .map(|(p, _)| *p)
            })
            .collect();
        match picked {
            Some(p) if !p.is_empty() => return p,
            _ => println!("Numbers of the list, please."),
        }
    }
}

/// An own account on the terminal: the last four characters of its IBAN
/// only, so the lines next to the report block do not show it.
fn short_iban(info: &AccountInfo) -> String {
    info.iban.as_ref().map_or_else(String::new, |i| {
        let s = i.as_str();
        format!("…{}", &s[s.len().saturating_sub(4)..])
    })
}

fn describe_schedule(s: &Schedule) -> String {
    let every = match s.every {
        Interval::Months(1) => "monthly".to_string(),
        Interval::Months(n) => format!("every {n} months"),
        Interval::Weeks(1) => "weekly".to_string(),
        Interval::Weeks(n) => format!("every {n} weeks"),
    };
    let day = match s.day {
        ExecutionDay::Day(d) => format!("on day {d}"),
        ExecutionDay::Ultimo => "on the last day".to_string(),
        ExecutionDay::UltimoMinus(k) => format!("{k} day(s) before the last day"),
        ExecutionDay::Weekday(w) => format!("on {w:?}"),
    };
    let last = s.last.map_or_else(String::new, |l| format!(", last {l}"));
    format!("{every} {day}, first {}{last}", s.first)
}

fn flag(f: Option<bool>) -> &'static str {
    match f {
        Some(true) => "J",
        Some(false) => "N",
        None => "-",
    }
}

fn notice_codes(notices: &[Notice]) -> String {
    notices
        .iter()
        .filter_map(|n| n.code().map(|c| c.code.as_str().to_string()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn label(e: &RunError) -> String {
    match e {
        RunError::Fints(e) => outcome_label(e),
        RunError::TanTimeout => "TanTimeout".to_string(),
    }
}

fn upd_says(a: Allowance) -> &'static str {
    match a {
        Allowance::Yes => "lists",
        Allowance::No => "does not list",
        _ => "is open about",
    }
}

/// What the run saw: values the trace must not hold, and facts without
/// personal data for the report.
#[derive(Default)]
struct Seen {
    secrets: Vec<(&'static str, String)>,
    facts: Vec<String>,
    /// The order `create` sent, unless the bank definitely refused it.
    pending: Option<create::Pending>,
}

impl Seen {
    fn payee(&mut self, name: &str, iban: &str, purpose: &str) {
        self.secrets.extend([
            ("payee name", name.to_string()),
            ("payee IBAN", iban.to_string()),
        ]);
        // The default of a new order is no personal data, and short enough
        // to be found in a bank's own text.
        if purpose != create::DEFAULT_PURPOSE {
            self.secrets.push(("purpose", purpose.to_string()));
        }
    }
}

fn show_standing(
    alias: &str,
    result: &Result<Completed<Listing<StandingOrder>>, RunError>,
    today: Date,
    seen: &mut Seen,
) {
    let done = match result {
        Ok(done) => done,
        Err(e) => {
            println!("  Standing orders: rejected: {e}");
            seen.facts
                .push(format!("account {alias}: HKCDB failed: {}", label(e)));
            return;
        }
    };
    let listing = &done.value;
    println!("  Standing orders: {}", listing.orders.len());
    seen.facts.push(format!(
        "account {alias}: HKCDB {} order(s), {} unreadable, codes [{}]",
        listing.orders.len(),
        listing.unreadable.len(),
        notice_codes(&done.notices)
    ));
    for (i, o) in listing.orders.iter().enumerate() {
        let p = &o.payment;
        seen.payee(&p.payee_name, p.payee_iban.as_str(), &p.purpose);
        let next = match o.next_execution {
            Some(x) if x.computed => format!("{} (computed)", x.date),
            Some(x) => format!("{} (from the bank)", x.date),
            None => "none (ended)".into(),
        };
        println!(
            "  {}) {} {}  {} EUR  \"{}\"\n     {}; next {next}; ID {}; changeable {} deletable {}{}",
            i + 1,
            p.payee_name,
            p.payee_iban.as_str(),
            p.amount,
            p.purpose,
            describe_schedule(&o.schedule),
            o.order_id.as_deref().unwrap_or("-"),
            flag(o.changeable),
            flag(o.deletable),
            if o.suspended { "; suspended" } else { "" }
        );
        // What ReqdExctnDt held, as far as the next date tells.
        let date = match o.next_execution {
            Some(x) if !x.computed && x.date == o.schedule.first => "ReqdExctnDt = the first date",
            Some(x) if !x.computed && o.schedule.next_on_or_after(x.date) == Some(x.date) => {
                "ReqdExctnDt = the next date on the schedule"
            }
            Some(x) if !x.computed => {
                "ReqdExctnDt = a future date off the nominal schedule (business day?)"
            }
            Some(_) if o.schedule.first >= today => {
                "ReqdExctnDt = 1999-01-01 or absent (the first date is ahead): computed"
            }
            Some(_) => "ReqdExctnDt = 1999-01-01, absent or past: computed",
            None => "no next date: the schedule has ended",
        };
        seen.facts.push(format!(
            "  order {}: {}, {date}, first date {}, order ID {}, changeable {} deletable {}{}",
            i + 1,
            match o.schedule.every {
                Interval::Months(n) => format!("every {n} month(s)"),
                Interval::Weeks(n) => format!("every {n} week(s)"),
            },
            if o.schedule.first >= today {
                "ahead"
            } else {
                "past"
            },
            if o.order_id.is_some() { "yes" } else { "no" },
            flag(o.changeable),
            flag(o.deletable),
            if o.suspended { ", suspended" } else { "" }
        ));
    }
    for u in &listing.unreadable {
        println!("  unreadable order: {}", u.error);
    }
}

fn show_scheduled(
    alias: &str,
    result: &Result<Completed<Listing<ScheduledTransfer>>, RunError>,
    seen: &mut Seen,
) {
    let done = match result {
        Ok(done) => done,
        Err(e) => {
            println!("  Scheduled transfers: rejected: {e}");
            seen.facts
                .push(format!("account {alias}: HKCSB failed: {}", label(e)));
            return;
        }
    };
    let listing = &done.value;
    println!("  Scheduled transfers: {}", listing.orders.len());
    seen.facts.push(format!(
        "account {alias}: HKCSB {} order(s), {} unreadable, codes [{}]",
        listing.orders.len(),
        listing.unreadable.len(),
        notice_codes(&done.notices)
    ));
    for (i, o) in listing.orders.iter().enumerate() {
        let p = &o.payment;
        seen.payee(&p.payee_name, p.payee_iban.as_str(), &p.purpose);
        println!(
            "  {}) {} {}  {} EUR  \"{}\"\n     on {}; ID {}; changeable {} deletable {}",
            i + 1,
            p.payee_name,
            p.payee_iban.as_str(),
            p.amount,
            p.purpose,
            o.execution_date,
            o.order_id.as_deref().unwrap_or("-"),
            flag(o.changeable),
            flag(o.deletable)
        );
        seen.facts.push(format!(
            "  transfer {}: order ID {}, changeable {} deletable {}",
            i + 1,
            if o.order_id.is_some() { "yes" } else { "no" },
            flag(o.changeable),
            flag(o.deletable)
        ));
    }
    for u in &listing.unreadable {
        println!("  unreadable transfer: {}", u.error);
    }
}

/// The own accounts' identifiers and holders: the trace must not hold them.
fn own_accounts(accounts: &[AccountInfo], seen: &mut Seen) {
    for acc in accounts {
        if let Some(iban) = &acc.iban {
            seen.secrets.push(("IBAN", iban.as_str().to_string()));
        }
        if let Some(number) = &acc.number {
            seen.secrets.push(("account number", number.clone()));
        }
        for owner in &acc.owner {
            seen.secrets.push(("holder name", owner.clone()));
        }
    }
}

fn show(report: &StandingReport, today: Date, seen: &mut Seen) {
    own_accounts(&report.accounts, seen);
    if report.listed.is_empty() {
        println!("No account the bank offers a listing for.");
        seen.facts
            .push("no account with a listing in the BPD".into());
    }
    for StandingAccount {
        position,
        upd,
        standing,
        scheduled,
    } in &report.listed
    {
        let info = &report.accounts[position - 1];
        let alias = format!("#{position}");
        println!(
            "\nAccount {alias}: {}  {}",
            short_iban(info),
            info.product_name.as_deref().unwrap_or("")
        );
        seen.facts.push(format!(
            "account {alias}: the UPD {} HKCDB and {} HKCSB",
            upd_says(upd[0]),
            upd_says(upd[1])
        ));
        if let Some(r) = standing {
            show_standing(&alias, r, today, seen);
        }
        if let Some(r) = scheduled {
            show_scheduled(&alias, r, seen);
        }
    }
}

#[tokio::main]
async fn main() -> Res<()> {
    let blz = env("FINTS_BLZ")?;
    let user = env("FINTS_USER")?;
    let pin = env("FINTS_PIN")?;
    let product = env("FINTS_PRODUCT_ID")?;
    let usage = "usage: standing_orders <out.trace.json> [create|change|delete]";
    let out = std::env::args().nth(1).ok_or(usage)?;
    let mode = match std::env::args().nth(2).as_deref() {
        None => None,
        Some("create") => Some(Mode::Create),
        Some("change") => Some(Mode::Change),
        Some("delete") => Some(Mode::Delete),
        Some(_) => return Err(usage.into()),
    };

    let config = match (
        fints_client::bank_by_blz(&blz),
        std::env::var("FINTS_URL").ok(),
    ) {
        (Some(c), None) => c,
        (Some(c), Some(url)) => c.with_url(url),
        (None, Some(url)) => BankConfig::new("Testbank", &blz, "TESTDEFFXXX", url),
        (None, None) => {
            return Err(format!("BLZ {blz} is not in the registry; set FINTS_URL").into());
        }
    };
    // The replay runs the same jobs, so recording and replay drive the
    // client the same way.
    let recorder = recorder()?;
    let client = BankClient::new(config, ProductId::new(&product))
        .with_transport(recorder.wrap(Arc::new(HttpTransport::new()?)));
    let today = client.now().date();
    let (user_id, pin_value) = (UserId::new(&user), Pin::new(&pin));

    let mut seen = Seen::default();
    // How the run ended, as kinds of error only (no error text), and the
    // error to print.
    let (outcome, failure): (String, Option<String>) = match mode {
        None => {
            let opts = RunOptions {
                timeout: Duration::from_secs(300),
                on_event,
                typed_tan,
                wait_for_user,
                ..RunOptions::new(0)
            };
            let report = standing_run(&client, &user_id, &pin_value, &opts, choose).await;
            match &report {
                Err(e) => (label(e), Some(e.to_string())),
                Ok(report) => {
                    show(report, today, &mut seen);
                    let failed: Vec<String> = report
                        .errors()
                        .map(|(job, e)| format!("{job:?} {}", label(e)))
                        .collect();
                    let outcome = if failed.is_empty() {
                        "completed".to_string()
                    } else {
                        format!("completed; failed: {}", failed.join(", "))
                    };
                    (outcome, None)
                }
            }
        }
        Some(mode) => {
            let result = edit_run(&client, &user_id, &pin_value, mode, today, &mut seen).await;
            match result {
                Ok(()) => ("completed".to_string(), None),
                Err(e) => {
                    let outcome = match e.downcast_ref::<FinTSError>() {
                        Some(e) => outcome_label(e),
                        None if e.to_string().starts_with("cancelled") => "cancelled".into(),
                        None => "stopped".into(),
                    };
                    (outcome, Some(e.to_string()))
                }
            }
        }
    };
    let keep = review_unknown(&recorder);
    let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
    let mut trace = recorder.trace_keeping(&keep);
    trace.client.outcome = Some(outcome.clone());

    println!("\nSummary of the trace:");
    print!("{}", trace.summary_table());
    println!("\nFacts for the report (no names, IBANs, amounts or purposes):");
    println!("  today {today}");
    for f in &seen.facts {
        println!("  {f}");
    }
    if let Some(e) = &failure {
        // `scripts/try-bank.sh` names the file after the first words.
        if outcome == "cancelled" {
            println!("The run was cancelled (the trace is written all the same): {e}");
        } else {
            println!("The run failed (the trace is written all the same): {e}");
        }
    }

    let what = match mode {
        None => "listings only".to_string(),
        Some(Mode::Create) => "one new order".to_string(),
        Some(Mode::Change) => "one change of a listed order".to_string(),
        Some(Mode::Delete) => "one delete of a listed order".to_string(),
    };
    trace.comment = format!(
        "Recorded with examples/standing_orders.rs at BLZ {blz}: {what}, {} exchanges.\n\
         Masked by the library, anonymised by Trace::from_exchanges; reviewed by hand.",
        trace.exchanges.len()
    );
    let pending = seen.pending.take();
    let written = write_trace(
        &out,
        &trace,
        vec![("user ID", user), ("PIN", pin), ("product ID", product)],
        seen.secrets,
    );
    // Last on the terminal, whatever went wrong before.
    if let Some(pending) = pending {
        pending.warn(&blz);
    }
    written
}

/// Writes the trace, unless it still holds one of the values.
fn write_trace(
    out: &str,
    trace: &fints_client::trace::Trace,
    mut secrets: Vec<(&'static str, String)>,
    seen: Vec<(&'static str, String)>,
) -> Res<()> {
    let text = trace.to_json();
    secrets.extend(seen);
    let leaks: Vec<&str> = secrets
        .iter()
        .filter(|(_, v)| v.len() >= 4 && contains_value(&text, v))
        .map(|(what, _)| *what)
        .collect();
    if !leaks.is_empty() {
        let held = format!("{out}.leak");
        std::fs::write(&held, &text)?;
        return Err(format!(
            "not written to {out}: the trace still contains: {}. Kept as {held}; \
             review and mask it by hand, never share it as is",
            leaks.join(", ")
        )
        .into());
    }
    std::fs::write(out, text)?;
    println!("{} exchanges written to {out}", trace.exchanges.len());
    Ok(())
}

// ── create, change and delete ────────────────────────────────────────────────────

/// What the run does with the order it is given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Create,
    Change,
    Delete,
}

/// The listings of one account, read in the run's dialog.
struct Orders {
    standing: Vec<StandingOrder>,
    scheduled: Vec<ScheduledTransfer>,
    unreadable: usize,
}

/// One listed order, picked by number.
enum Picked {
    Standing(StandingOrder),
    Scheduled(ScheduledTransfer),
}

fn offered(caps: &Capabilities, info: &AccountInfo, job: JobKind) -> bool {
    caps.accounts
        .iter()
        .find(|c| c.key == info.key)
        .and_then(|c| c.job(job))
        .is_some_and(|j| matches!(j.support, Support::Available { .. }))
}

/// The jobs of a mode: (listing, create, change or delete) per kind of order.
fn jobs_of(mode: Mode) -> [(JobKind, JobKind); 2] {
    match mode {
        Mode::Create => [
            (JobKind::StandingOrders, JobKind::CreateStandingOrder),
            (
                JobKind::ScheduledTransfers,
                JobKind::CreateScheduledTransfer,
            ),
        ],
        Mode::Change => [
            (JobKind::StandingOrders, JobKind::ChangeStandingOrder),
            (
                JobKind::ScheduledTransfers,
                JobKind::ChangeScheduledTransfer,
            ),
        ],
        Mode::Delete => [
            (JobKind::StandingOrders, JobKind::DeleteStandingOrder),
            (
                JobKind::ScheduledTransfers,
                JobKind::DeleteScheduledTransfer,
            ),
        ],
    }
}

async fn edit_run(
    client: &BankClient,
    user: &UserId,
    pin: &Pin,
    mode: Mode,
    today: Date,
    seen: &mut Seen,
) -> Res<()> {
    let creds = Credentials::new(user.clone(), pin.clone());
    let state = SessionState::new(&client.config().blz, user);
    let (mut dialog, step) = jobs::open(client, &creds, &state).await?;
    let result = edit_flow(&mut dialog, step, mode, today, seen).await;
    // End the dialog in every outcome; a failed end changes nothing.
    let _ = dialog.end().await;
    result
}

async fn edit_flow(
    dialog: &mut Dialog,
    step: Step<jobs::Opened>,
    mode: Mode,
    today: Date,
    seen: &mut Seen,
) -> Res<()> {
    let Some(opened) = drive(dialog, step, &mut seen.secrets).await? else {
        return Err("cancelled at login".into());
    };
    let accounts = opened.value.accounts;
    own_accounts(&accounts, seen);
    let caps = dialog.capabilities(&[]);
    let [standing_jobs, scheduled_jobs] = jobs_of(mode);
    let both = |info: &AccountInfo, (list, act): (JobKind, JobKind)| {
        offered(&caps, info, list) && offered(&caps, info, act)
    };
    let candidates: Vec<(usize, &AccountInfo)> = accounts
        .iter()
        .enumerate()
        .map(|(i, a)| (i + 1, a))
        .filter(|(_, a)| a.iban.is_some() && !a.is_depot())
        .filter(|(_, a)| both(a, standing_jobs) || both(a, scheduled_jobs))
        .collect();
    let (position, info) = pick_account(&candidates)?;
    let alias = format!("#{position}");
    let account = info.account()?;
    let kinds = [both(info, standing_jobs), both(info, scheduled_jobs)];

    let before = list_orders(dialog, &account, kinds, seen).await?;
    print_orders(&before);
    if mode == Mode::Create {
        let owner = info.owner.first().map(String::as_str);
        let account = (&account, alias.as_str(), owner);
        return create::create(dialog, &caps, account, &before, kinds, today, seen).await;
    }
    let picked = pick_order(&before)?;
    match (mode, picked) {
        (Mode::Create, _) => unreachable!("handled above"),
        (Mode::Change, Picked::Standing(o)) => {
            change_standing(dialog, &caps, &account, &alias, o, kinds, today, seen).await
        }
        (Mode::Change, Picked::Scheduled(o)) => {
            change_scheduled(dialog, &caps, &account, &alias, o, kinds, today, seen).await
        }
        (Mode::Delete, picked) => {
            delete_order(dialog, &caps, &account, &alias, picked, kinds, seen).await
        }
    }
}

fn pick_account<'a>(candidates: &[(usize, &'a AccountInfo)]) -> Res<(usize, &'a AccountInfo)> {
    match candidates {
        [] => Err("no account the bank offers this for".into()),
        [one] => Ok(*one),
        _ => {
            println!("\nAccounts:");
            for (n, (_, info)) in candidates.iter().enumerate() {
                println!(
                    "  {}) {}  {}",
                    n + 1,
                    short_iban(info),
                    info.product_name.as_deref().unwrap_or("")
                );
            }
            let n: usize = ask("Which account (number)? ")
                .parse()
                .ok()
                .filter(|n| (1..=candidates.len()).contains(n))
                .ok_or("cancelled: not a number of the list")?;
            Ok(candidates[n - 1])
        }
    }
}

async fn list_orders(
    dialog: &mut Dialog,
    account: &Account,
    [standing, scheduled]: [bool; 2],
    seen: &mut Seen,
) -> Res<Orders> {
    let mut orders = Orders {
        standing: Vec::new(),
        scheduled: Vec::new(),
        unreadable: 0,
    };
    if standing {
        let step = jobs::standing_orders(dialog, account).await?;
        let done = drive(dialog, step, &mut seen.secrets).await?;
        if let Some(done) = done {
            orders.unreadable += done.value.unreadable.len();
            orders.standing = done.value.orders;
        }
    }
    if scheduled {
        let step = jobs::scheduled_transfers(dialog, account).await?;
        let done = drive(dialog, step, &mut seen.secrets).await?;
        if let Some(done) = done {
            orders.unreadable += done.value.unreadable.len();
            orders.scheduled = done.value.orders;
        }
    }
    let listed = orders
        .standing
        .iter()
        .map(|o| (&o.payment, &o.order_id))
        .chain(orders.scheduled.iter().map(|o| (&o.payment, &o.order_id)));
    for (p, id) in listed {
        seen.payee(&p.payee_name, p.payee_iban.as_str(), &p.purpose);
        // Masked as pseudonyms; a bank text could still quote one.
        seen.secrets.extend(id.clone().map(|id| ("order ID", id)));
    }
    Ok(orders)
}

fn next_text(o: &StandingOrder) -> String {
    match o.next_execution {
        Some(x) if x.computed => format!("{} (computed)", x.date),
        Some(x) => format!("{} (from the bank)", x.date),
        None => "none (ended)".into(),
    }
}

fn print_orders(orders: &Orders) {
    println!();
    for (i, o) in orders.standing.iter().enumerate() {
        let p = &o.payment;
        println!(
            "  S{}) {} {}  {} EUR  \"{}\"\n      {}; next {}; changeable {} deletable {}",
            i + 1,
            p.payee_name,
            p.payee_iban.as_str(),
            p.amount,
            p.purpose,
            describe_schedule(&o.schedule),
            next_text(o),
            flag(o.changeable),
            flag(o.deletable)
        );
    }
    for (i, o) in orders.scheduled.iter().enumerate() {
        let p = &o.payment;
        println!(
            "  T{}) {} {}  {} EUR  \"{}\"\n      on {}; changeable {} deletable {}",
            i + 1,
            p.payee_name,
            p.payee_iban.as_str(),
            p.amount,
            p.purpose,
            o.execution_date,
            flag(o.changeable),
            flag(o.deletable)
        );
    }
    if orders.standing.is_empty() && orders.scheduled.is_empty() {
        println!("  (no orders)");
    }
    if orders.unreadable > 0 {
        println!(
            "  and {} order(s) that could not be read",
            orders.unreadable
        );
    }
}

fn pick_order(orders: &Orders) -> Res<Picked> {
    let answer = ask("\nWhich order (S1, T1, ...; Enter stops)? ").to_uppercase();
    if answer.is_empty() {
        return Err("cancelled: no order picked".into());
    }
    let mut chars = answer.chars();
    let kind = chars.next().map(String::from).unwrap_or_default();
    let n = chars.as_str();
    let n: usize = n
        .trim()
        .parse()
        .map_err(|_| "cancelled: not an order of the list")?;
    let picked = match kind.as_str() {
        "S" => n
            .checked_sub(1)
            .and_then(|i| orders.standing.get(i))
            .cloned()
            .map(Picked::Standing),
        "T" => n
            .checked_sub(1)
            .and_then(|i| orders.scheduled.get(i))
            .cloned()
            .map(Picked::Scheduled),
        _ => None,
    };
    picked.ok_or_else(|| "cancelled: not an order of the list".into())
}

/// An amount: Enter keeps `listed`; above `cap` only with
/// `FINTS_ALLOW_AMOUNT`.
fn ask_amount(listed: Decimal, cap: Decimal) -> Res<Decimal> {
    let answer = ask(&format!("Amount [{listed}]: "));
    if answer.is_empty() {
        return Ok(listed);
    }
    let amount: Decimal = answer
        .replace(',', ".")
        .parse()
        .map_err(|_| format!("stopped: {answer:?} is not an amount"))?;
    let allowed = std::env::var("FINTS_ALLOW_AMOUNT").is_ok_and(|v| !v.trim().is_empty());
    if amount > cap && !allowed {
        return Err(format!(
            "stopped: {amount} is above {cap}; set FINTS_ALLOW_AMOUNT to allow it"
        )
        .into());
    }
    Ok(amount)
}

fn ask_text(prompt: &str, listed: &str) -> String {
    let answer = ask(&format!("{prompt} [{listed}]: "));
    if answer.is_empty() {
        listed.to_string()
    } else {
        answer
    }
}

fn ask_date(prompt: &str, listed: Date) -> Res<Date> {
    let answer = ask(&format!("{prompt} [{listed}]: "));
    if answer.is_empty() {
        return Ok(listed);
    }
    Ok(answer
        .parse()
        .map_err(|_| format!("stopped: {answer:?} is not a date (YYYY-MM-DD)"))?)
}

fn confirm(prompt: &str) -> Res<()> {
    if ask(prompt).eq_ignore_ascii_case("y") {
        Ok(())
    } else {
        Err("cancelled before sending".into())
    }
}

/// Days from `today` to `date`, for the facts (no date of the order).
fn days_ahead(today: Date, date: Date) -> i64 {
    today.until(date).map_or(0, |s| i64::from(s.get_days()))
}

fn vop_kind(result: &Option<VopResult>) -> String {
    let Some(result) = result else {
        return "none".into();
    };
    let kinds: Vec<&str> = result
        .payees
        .iter()
        .map(|p| match &p.outcome {
            PayeeOutcome::Match => "match",
            PayeeOutcome::CloseMatch { .. } => "close match",
            PayeeOutcome::NoMatch => "no match",
            PayeeOutcome::NotApplicable { .. } => "not applicable",
            PayeeOutcome::Pending => "pending",
            PayeeOutcome::OtherId { .. } => "other ID",
        })
        .collect();
    format!("[{}]", kinds.join(", "))
}

fn changed_fact(code: &str, alias: &str, done: &Completed<OrderChanged>, seen: &mut Seen) {
    let c = &done.value;
    println!(
        "\nChanged: order ID {}{}, {:?}",
        c.order_id,
        c.previous_order_id
            .as_deref()
            .map_or_else(String::new, |p| format!(" (was {p})")),
        c.status
    );
    for notice in &done.notices {
        println!("  notice: {notice}");
    }
    seen.facts.push(format!(
        "account {alias}: {code} {:?}, new order ID {}, payee check {}, codes [{}]",
        c.status,
        if c.previous_order_id.is_some() {
            "yes"
        } else {
            "no"
        },
        vop_kind(&c.payee_check),
        notice_codes(&done.notices)
    ));
}

fn deleted_fact(code: &str, alias: &str, done: &Completed<OrderDeleted>, seen: &mut Seen) {
    println!(
        "\nDeleted: order ID {}, {:?}",
        done.value.order_id, done.value.status
    );
    for notice in &done.notices {
        println!("  notice: {notice}");
    }
    seen.facts.push(format!(
        "account {alias}: {code} {:?}, codes [{}]",
        done.value.status,
        notice_codes(&done.notices)
    ));
}

#[allow(clippy::too_many_arguments)]
async fn change_standing(
    dialog: &mut Dialog,
    caps: &Capabilities,
    account: &Account,
    alias: &str,
    order: StandingOrder,
    kinds: [bool; 2],
    today: Date,
    seen: &mut Seen,
) -> Res<()> {
    let rules = caps
        .standing_orders
        .clone()
        .ok_or("stopped: the bank sends no standing-order parameters")?;
    let fields = order.editable(&rules);
    if !(fields.amount || fields.purpose || fields.first_execution) {
        return Err(
            "cancelled: the bank lets neither amount, purpose nor first date of this order change"
                .into(),
        );
    }
    let mut edit = order.edit();
    if fields.amount {
        edit.payment.amount = ask_amount(edit.payment.amount, CAP)?;
    }
    if fields.purpose {
        edit.payment.purpose = ask_text("Purpose", &edit.payment.purpose);
    }
    if fields.first_execution {
        edit.schedule.first = ask_date("First execution", edit.schedule.first)?;
    }
    let p = &order.payment;
    let changed: Vec<&str> = [
        (edit.payment.amount != p.amount, "amount"),
        (edit.payment.purpose != p.purpose, "purpose"),
        (edit.schedule.first != order.schedule.first, "first date"),
    ]
    .into_iter()
    .filter_map(|(c, name)| c.then_some(name))
    .collect();
    if changed.is_empty() {
        return Err("cancelled: nothing changed".into());
    }
    seen.secrets.push(("purpose", edit.payment.purpose.clone()));
    edit.check(&rules, today)
        .map_err(|e| format!("stopped: refused before sending: {e}"))?;
    println!(
        "\nSending the change: {} EUR, \"{}\", {}",
        edit.payment.amount,
        edit.payment.purpose,
        describe_schedule(&edit.schedule)
    );
    confirm("Send it? [y/N] ")?;
    seen.facts.push(format!(
        "account {alias}: HKCDN changes {}; first date {:+} day(s) from today, {}; next execution {}",
        changed.join(", "),
        days_ahead(today, edit.schedule.first),
        if edit.schedule.first == order.schedule.first {
            "sent as listed"
        } else {
            "changed"
        },
        match order.next_execution {
            Some(x) if x.computed => "computed",
            Some(_) => "from the bank",
            None => "none",
        }
    ));
    let step = jobs::change_standing_order(dialog, &edit).await?;
    let Some(done) = drive(dialog, step, &mut seen.secrets).await? else {
        return Err("cancelled at the payee check".into());
    };
    changed_fact("HKCDN", alias, &done, seen);

    let after = list_orders(dialog, account, kinds, seen).await?;
    println!("\nListed again:");
    print_orders(&after);
    let id = Some(done.value.order_id.as_str());
    let Some(now) = after.standing.iter().find(|o| o.order_id.as_deref() == id) else {
        seen.facts.push(format!(
            "account {alias}: after HKCDN the order is not listed under its ID"
        ));
        return Ok(());
    };
    let (s, e) = (&now.schedule, &edit.schedule);
    seen.facts.push(format!(
        "account {alias}: after HKCDN: amount as sent {}, purpose as sent {}, unit/interval/day as before {}, \
         last date as before {}, first date as sent {} ({:+} day(s) from today), next execution {}",
        yes(now.payment.amount == edit.payment.amount),
        yes(now.payment.purpose == edit.payment.purpose),
        yes(s.every == order.schedule.every && s.day == order.schedule.day),
        yes(s.last == order.schedule.last),
        yes(s.first == e.first),
        days_ahead(today, s.first),
        match now.next_execution {
            Some(x) if x.computed => "computed",
            Some(_) => "from the bank",
            None => "none",
        }
    ));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn change_scheduled(
    dialog: &mut Dialog,
    caps: &Capabilities,
    account: &Account,
    alias: &str,
    order: ScheduledTransfer,
    kinds: [bool; 2],
    today: Date,
    seen: &mut Seen,
) -> Res<()> {
    let rules = caps
        .scheduled_transfers
        .clone()
        .ok_or("stopped: the bank sends no scheduled-transfer parameters")?;
    if rules.change.is_none() || order.changeable == Some(false) {
        return Err("cancelled: the bank does not let this transfer change".into());
    }
    let mut edit = order.edit();
    edit.payment.amount = ask_amount(edit.payment.amount, CAP)?;
    edit.payment.purpose = ask_text("Purpose", &edit.payment.purpose);
    edit.execution_date = ask_date("Execution date", edit.execution_date)?;
    let p = &order.payment;
    let changed: Vec<&str> = [
        (edit.payment.amount != p.amount, "amount"),
        (edit.payment.purpose != p.purpose, "purpose"),
        (edit.execution_date != order.execution_date, "date"),
    ]
    .into_iter()
    .filter_map(|(c, name)| c.then_some(name))
    .collect();
    if changed.is_empty() {
        return Err("cancelled: nothing changed".into());
    }
    seen.secrets.push(("purpose", edit.payment.purpose.clone()));
    edit.check(&rules, today)
        .map_err(|e| format!("stopped: refused before sending: {e}"))?;
    println!(
        "\nSending the change: {} EUR, \"{}\", on {}",
        edit.payment.amount, edit.payment.purpose, edit.execution_date
    );
    confirm("Send it? [y/N] ")?;
    seen.facts.push(format!(
        "account {alias}: HKCSA changes {}; date {:+} day(s) from today",
        changed.join(", "),
        days_ahead(today, edit.execution_date)
    ));
    let step = jobs::change_scheduled_transfer(dialog, &edit).await?;
    let Some(done) = drive(dialog, step, &mut seen.secrets).await? else {
        return Err("cancelled at the payee check".into());
    };
    changed_fact("HKCSA", alias, &done, seen);

    let after = list_orders(dialog, account, kinds, seen).await?;
    println!("\nListed again:");
    print_orders(&after);
    let id = Some(done.value.order_id.as_str());
    let now = after.scheduled.iter().find(|o| o.order_id.as_deref() == id);
    seen.facts.push(match now {
        None => format!("account {alias}: after HKCSA the transfer is not listed under its ID"),
        Some(now) => format!(
            "account {alias}: after HKCSA: amount as sent {}, purpose as sent {}, date as sent {}",
            yes(now.payment.amount == edit.payment.amount),
            yes(now.payment.purpose == edit.payment.purpose),
            yes(now.execution_date == edit.execution_date)
        ),
    });
    Ok(())
}

async fn delete_order(
    dialog: &mut Dialog,
    caps: &Capabilities,
    account: &Account,
    alias: &str,
    picked: Picked,
    kinds: [bool; 2],
    seen: &mut Seen,
) -> Res<()> {
    let refused = |e| format!("stopped: refused before sending: {e}");
    let (code, id) = match &picked {
        Picked::Standing(o) => {
            let rules = caps
                .standing_orders
                .clone()
                .ok_or("stopped: the bank sends no standing-order parameters")?;
            o.check_delete(&rules).map_err(refused)?;
            println!(
                "\nDeleting the standing order {}",
                order_line(&o.payment, &describe_schedule(&o.schedule), &o.order_id)
            );
            ("HKCDL", o.order_id.clone())
        }
        Picked::Scheduled(o) => {
            let rules = caps
                .scheduled_transfers
                .clone()
                .ok_or("stopped: the bank sends no scheduled-transfer parameters")?;
            o.check_delete(&rules).map_err(refused)?;
            println!(
                "\nDeleting the scheduled transfer {}",
                order_line(&o.payment, &format!("on {}", o.execution_date), &o.order_id)
            );
            ("HKCSL", o.order_id.clone())
        }
    };
    confirm("Delete it? [y/N] ")?;
    let done = match &picked {
        Picked::Standing(o) => {
            let step = jobs::delete_standing_order(dialog, o).await?;
            drive(dialog, step, &mut seen.secrets).await?
        }
        Picked::Scheduled(o) => {
            let step = jobs::delete_scheduled_transfer(dialog, o).await?;
            drive(dialog, step, &mut seen.secrets).await?
        }
    };
    let Some(done) = done else {
        return Err("cancelled at the payee check".into());
    };
    deleted_fact(code, alias, &done, seen);

    let after = list_orders(dialog, account, kinds, seen).await?;
    println!("\nListed again:");
    print_orders(&after);
    let listed = match picked {
        Picked::Standing(_) => after.standing.iter().any(|o| o.order_id == id),
        Picked::Scheduled(_) => after.scheduled.iter().any(|o| o.order_id == id),
    };
    seen.facts.push(format!(
        "account {alias}: after {code} the order is still listed: {}",
        yes(listed)
    ));
    Ok(())
}

/// One order for the confirmation prompt: payee, IBAN, amount, purpose,
/// when, order ID.
fn order_line(p: &fints_client::jobs::Payment, when: &str, id: &Option<String>) -> String {
    format!(
        "to {} {}, {} EUR, \"{}\"\n  {when}; order ID {}",
        p.payee_name,
        p.payee_iban.as_str(),
        p.amount,
        p.purpose,
        id.as_deref().unwrap_or("-")
    )
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
