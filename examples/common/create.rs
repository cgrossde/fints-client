//! `standing_orders <out> create`: creates ONE REAL ORDER, a scheduled
//! transfer or a standing order, and then lists the account again, at once
//! and as often as asked, to see when the bank shows the new order.
//!
//! After the login and the listing of one account it asks for the kind, the
//! payee (name, IBAN, optional BIC), the amount (default 1.00; more only
//! with `FINTS_ALLOW_AMOUNT`), the purpose and the dates, checks the order
//! (`NewScheduledTransfer::check`, `NewStandingOrder::check`), asks
//! `[y/N]` and runs the job. The facts say what came back, whether and
//! after how many seconds the order is listed (found by order ID or
//! end-to-end ID), and whether it is listed as sent.

use std::sync::atomic::Ordering;

use fints_client::jobs::{NewScheduledTransfer, NewStandingOrder, OrderCreated, Transfer};
use jiff::ToSpan as _;
use jiff::civil::Weekday;

use super::drive::TAN_ASKED;
use super::*;

/// Largest amount without `FINTS_ALLOW_AMOUNT`, and the default.
const CAP: Decimal = Decimal::from_parts(100, 0, 0, false, 2);
pub const DEFAULT_PURPOSE: &str = "Test";
/// How far ahead the date is proposed, so there is time to delete.
const AHEAD: i64 = 14;

/// The order this run sent and may have left at the bank.
pub struct Pending {
    standing: bool,
    /// The execution date, of a standing order the first one.
    date: Date,
    /// The bank said it took the order.
    taken: bool,
}

impl Pending {
    pub fn warn(&self, blz: &str) {
        let (kind, when, letter) = if self.standing {
            ("standing order", "first on", 'S')
        } else {
            ("scheduled transfer", "on", 'T')
        };
        let state = if self.taken {
            "THE ORDER IS REAL"
        } else {
            "THE ORDER MAY BE AT THE BANK (unless it says above that nothing was sent)"
        };
        println!(
            "\n*** {state}: the {kind} {when} {date} will be executed on its date unless deleted. ***\n\
             Delete it (pick the {letter} order of that date):\n\n    \
             scripts/try-bank.sh {blz} --standing-orders --delete\n\n\
             If the bank refuses the delete today, run it again tomorrow.",
            date = self.date,
        );
    }
}

enum New {
    Scheduled(NewScheduledTransfer),
    Standing(NewStandingOrder),
}

impl New {
    fn transfer(&self) -> &Transfer {
        match self {
            New::Scheduled(n) => &n.transfer,
            New::Standing(n) => &n.transfer,
        }
    }

    fn date(&self) -> Date {
        match self {
            New::Scheduled(n) => n.execution_date,
            New::Standing(n) => n.schedule.first,
        }
    }

    fn standing(&self) -> bool {
        matches!(self, New::Standing(_))
    }

    fn kind(&self) -> &'static str {
        if self.standing() {
            "standing order"
        } else {
            "scheduled transfer"
        }
    }

    fn code(&self) -> &'static str {
        if self.standing() { "HKCDE" } else { "HKCSE" }
    }
}

fn blz() -> String {
    std::env::var("FINTS_BLZ").unwrap_or_else(|_| "<BLZ>".into())
}

fn plus(today: Date, days: i64) -> Date {
    today.saturating_add(days.days())
}

/// The day a schedule with this first date runs on: its day of the month
/// (never the 31st) or its weekday, when the bank offers it.
fn day_of(
    first: Date,
    every: Interval,
    month: &[ExecutionDay],
    week: &[Weekday],
) -> Option<ExecutionDay> {
    match every {
        Interval::Months(_) => {
            let day = ExecutionDay::Day(first.day() as u8);
            (first.day() < 31 && month.contains(&day)).then_some(day)
        }
        Interval::Weeks(_) => week
            .contains(&first.weekday())
            .then(|| ExecutionDay::Weekday(first.weekday())),
    }
}

/// Whether to create a standing order (else a scheduled transfer).
fn ask_kind([standing, scheduled]: [bool; 2]) -> Res<bool> {
    println!("\nWhich kind of order? This run creates exactly one.");
    if scheduled {
        println!("  1) scheduled transfer (once, on a date)");
    }
    if standing {
        println!("  2) standing order (repeating)");
    }
    match ask("Number: ").as_str() {
        "1" if scheduled => Ok(false),
        "2" if standing => Ok(true),
        _ => Err("cancelled: not a number of the list".into()),
    }
}

fn ask_payment(account: &Account) -> Res<Transfer> {
    let payee_name = ask("Payee name: ");
    let payee_iban = ask("Payee IBAN: ").replace(' ', "").to_uppercase();
    let bic = ask("Payee BIC (optional): ");
    if payee_name.is_empty() || payee_iban.is_empty() {
        return Err("cancelled: no payee".into());
    }
    let amount = ask_amount(CAP, CAP)?;
    let purpose = ask_text("Purpose", DEFAULT_PURPOSE);
    Ok(Transfer {
        from: account.clone(),
        debtor_name: None,
        payee_name,
        payee_iban,
        payee_bic: (!bic.is_empty()).then_some(bic),
        amount,
        purpose,
        end_to_end_id: None,
        instant: jobs::Instant::No,
    })
}

fn ask_scheduled(
    caps: &Capabilities,
    account: &Account,
    owner: Option<&str>,
    today: Date,
) -> Res<New> {
    let rules = caps
        .scheduled_transfers
        .clone()
        .ok_or("stopped: the bank sends no scheduled-transfer parameters")?;
    let lead = rules.create.ok_or("stopped: the bank offers no HKCSE")?;
    let transfer = ask_payment(account)?;
    let (min, max) = (i64::from(lead.min), i64::from(lead.max));
    println!(
        "The bank takes a date from {} to {}.",
        plus(today, min),
        plus(today, max)
    );
    let execution_date = ask_date("Execution date", plus(today, AHEAD.clamp(min, max)))?;
    let new = NewScheduledTransfer {
        transfer,
        execution_date,
    };
    new.check(&rules, today, owner)
        .map_err(|e| format!("stopped: refused before sending: {e}"))?;
    Ok(New::Scheduled(new))
}

fn interval_text(every: Interval) -> String {
    match every {
        Interval::Months(1) => "monthly".into(),
        Interval::Months(n) => format!("every {n} months"),
        Interval::Weeks(1) => "weekly".into(),
        Interval::Weeks(n) => format!("every {n} weeks"),
    }
}

/// One of the offered intervals; Enter for monthly.
fn ask_interval(offered: &[Interval]) -> Res<Interval> {
    let default = offered
        .iter()
        .position(|i| *i == Interval::Months(1))
        .unwrap_or(0);
    println!("\nIntervals the bank offers:");
    for (n, i) in offered.iter().enumerate() {
        println!("  {}) {}", n + 1, interval_text(*i));
    }
    let answer = ask(&format!("Number [{}]: ", default + 1));
    let n = if answer.is_empty() {
        default + 1
    } else {
        answer.parse().unwrap_or(0)
    };
    Ok(*n
        .checked_sub(1)
        .and_then(|i| offered.get(i))
        .ok_or("cancelled: not a number of the list")?)
}

fn ask_standing(
    caps: &Capabilities,
    account: &Account,
    owner: Option<&str>,
    today: Date,
) -> Res<New> {
    let rules = caps
        .standing_orders
        .clone()
        .ok_or("stopped: the bank sends no standing-order parameters")?;
    let create = rules
        .create
        .clone()
        .ok_or("stopped: the bank offers no HKCDE")?;
    let transfer = ask_payment(account)?;
    let months = create.months.iter().map(|n| Interval::Months(*n));
    let weeks = create.weeks.iter().map(|n| Interval::Weeks(*n));
    let every = ask_interval(&months.chain(weeks).collect::<Vec<_>>())?;

    let (min, max) = (
        i64::from(create.lead_days.min),
        i64::from(create.lead_days.max),
    );
    let target = AHEAD.clamp(min, max);
    let day = |d: Date| day_of(d, every, &create.month_days, &create.week_days);
    // From two weeks ahead on; before that only if nothing later fits.
    let proposed = (target..=max)
        .chain((min..target).rev())
        .map(|n| plus(today, n))
        .find(|d| day(*d).is_some())
        .ok_or("stopped: no execution day in the bank's lead time")?;
    println!(
        "The bank takes a first execution from {} to {}, on {}.",
        plus(today, min),
        plus(today, max),
        match every {
            Interval::Months(_) => "an offered day of the month (never the 31st)",
            Interval::Weeks(_) => "an offered weekday",
        }
    );
    let first = ask_date("First execution", proposed)?;
    let day = day(first).ok_or("stopped: the bank does not offer this day")?;
    let answer = ask("Last execution (YYYY-MM-DD; Enter for none): ");
    let last = if answer.is_empty() {
        None
    } else {
        Some(
            answer
                .parse()
                .map_err(|_| format!("stopped: {answer:?} is not a date (YYYY-MM-DD)"))?,
        )
    };
    let new = NewStandingOrder {
        transfer,
        schedule: Schedule {
            first,
            last,
            every,
            day,
        },
    };
    new.check(&rules, today, owner)
        .map_err(|e| format!("stopped: refused before sending: {e}"))?;
    Ok(New::Standing(new))
}

fn show_new(new: &New) {
    let t = new.transfer();
    let when = match new {
        New::Scheduled(n) => format!("once, on {}", n.execution_date),
        New::Standing(n) => describe_schedule(&n.schedule),
    };
    println!(
        "\nThis will be sent: a {} from this account\n  \
         to      {} {}{}\n  amount  {} EUR\n  purpose \"{}\"\n  when    {when}",
        new.kind(),
        t.payee_name,
        t.payee_iban,
        t.payee_bic
            .as_deref()
            .map_or_else(String::new, |b| format!(" (BIC {b})")),
        t.amount,
        t.purpose
    );
}

/// The facts of what is sent: no date, only its distance from today.
fn sent_fact(alias: &str, new: &New, today: Date) -> String {
    let schedule = match new {
        New::Scheduled(_) => String::new(),
        New::Standing(n) => format!(
            ", {}, on a {}, last date {}",
            interval_text(n.schedule.every),
            match n.schedule.day {
                ExecutionDay::Weekday(_) => "weekday",
                _ => "day of the month",
            },
            if n.schedule.last.is_some() {
                "set"
            } else {
                "not set"
            }
        ),
    };
    format!(
        "account {alias}: {} {}; date {:+} day(s) from today{schedule}",
        new.code(),
        new.kind(),
        days_ahead(today, new.date())
    )
}

/// What a listing holds of the new order: by order ID, else by end-to-end
/// ID; then whether it is as sent.
fn find(orders: &Orders, new: &New, created: &OrderCreated) -> Option<String> {
    let listed: Vec<(&jobs::Payment, &Option<String>)> = if new.standing() {
        let standing = orders.standing.iter();
        standing.map(|o| (&o.payment, &o.order_id)).collect()
    } else {
        let scheduled = orders.scheduled.iter();
        scheduled.map(|o| (&o.payment, &o.order_id)).collect()
    };
    let by_id = listed
        .iter()
        .position(|(_, id)| created.order_id.is_some() && **id == created.order_id);
    let (i, by) = match by_id {
        Some(i) => (i, "order ID"),
        None => (
            listed.iter().position(|(p, _)| {
                p.end_to_end_id.as_deref() == Some(created.end_to_end_id.as_str())
            })?,
            "end-to-end ID",
        ),
    };
    let (payment, id) = listed[i];
    let sent = new.transfer();
    let dates = match new {
        New::Scheduled(n) => format!(
            "date as sent {}",
            yes(orders.scheduled[i].execution_date == n.execution_date)
        ),
        New::Standing(n) => {
            let s = &orders.standing[i].schedule;
            format!(
                "first date as sent {}, unit/interval/day as sent {}, last date as sent {}",
                yes(s.first == n.schedule.first),
                yes(s.every == n.schedule.every && s.day == n.schedule.day),
                yes(s.last == n.schedule.last)
            )
        }
    };
    Some(format!(
        "found by {by}: amount as sent {}, purpose as sent {}, {dates}, \
         listed order ID as returned {}",
        yes(payment.amount == sent.amount),
        yes(payment.purpose == sent.purpose),
        match &created.order_id {
            None => "none returned",
            Some(_) => yes(*id == created.order_id),
        }
    ))
}

/// How many more orders of the kind a listing has than the one before
/// creating: an order listed with neither identifier shows here.
fn more_than(before: &Orders, now: &Orders, new: &New) -> i64 {
    let count = |o: &Orders| {
        let read = if new.standing() {
            o.standing.len()
        } else {
            o.scheduled.len()
        };
        (read + o.unreadable) as i64
    };
    count(now) - count(before)
}

/// `None` at the end of the input, so a piped run cannot loop.
fn again() -> Option<String> {
    eprint!("\nWait, then press Enter to list again; q finishes: ");
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_lowercase()),
    }
}

/// Sends the order; TAN and payee check through the shared loop. `None`:
/// cancelled at the payee check.
async fn send(
    dialog: &mut Dialog,
    new: &New,
    seen: &mut Seen,
) -> fints_client::Result<Option<Completed<OrderCreated>>> {
    let step = match new {
        New::Scheduled(n) => jobs::create_scheduled_transfer(dialog, n).await?,
        New::Standing(n) => jobs::create_standing_order(dialog, n).await?,
    };
    drive(dialog, step, &mut seen.secrets).await
}

/// Lists the account until the person has seen enough, and notes after how
/// many seconds the new order was there.
#[allow(clippy::too_many_arguments)]
async fn watch(
    dialog: &mut Dialog,
    account: &Account,
    alias: &str,
    before: &Orders,
    new: &New,
    created: &OrderCreated,
    seen: &mut Seen,
) {
    let at = std::time::Instant::now();
    let only = [new.standing(), !new.standing()];
    let (mut listed_after, mut last) = (None, None);
    for n in 1.. {
        let orders = match list_orders(dialog, account, only, seen).await {
            Ok(orders) => orders,
            Err(e) => {
                println!(
                    "\nThe listing failed: {e}\nThe bank may have ended the idle dialog. \
                     To see the order, run:\n\n    scripts/try-bank.sh {} --standing-orders",
                    blz()
                );
                seen.facts.push(format!(
                    "account {alias}: listing {n} at {} s failed: {}",
                    at.elapsed().as_secs(),
                    e.downcast_ref::<FinTSError>()
                        .map_or_else(|| "stopped".to_string(), outcome_label)
                ));
                break;
            }
        };
        let secs = at.elapsed().as_secs();
        last = Some(secs);
        println!("\nListing {n}, {secs} s after creating:");
        print_orders(&orders);
        let found = find(&orders, new, created);
        if found.is_some() {
            listed_after.get_or_insert(secs);
        }
        let text = found.unwrap_or_else(|| {
            format!(
                "new order not there (orders since before creating: {:+})",
                more_than(before, &orders, new)
            )
        });
        println!("  -> {text}");
        seen.facts
            .push(format!("account {alias}: listing {n} at {secs} s: {text}"));
        if !matches!(again(), Some(a) if a != "q") {
            break;
        }
    }
    seen.facts.push(match (listed_after, last) {
        (Some(s), _) => format!("account {alias}: listed after {s} s"),
        (None, Some(s)) => format!("account {alias}: not in any listing up to {s} s"),
        (None, None) => format!("account {alias}: no listing after creating"),
    });
}

pub async fn create(
    dialog: &mut Dialog,
    caps: &Capabilities,
    (account, alias, owner): (&Account, &str, Option<&str>),
    before: &Orders,
    kinds: [bool; 2],
    today: Date,
    seen: &mut Seen,
) -> Res<()> {
    let new = if ask_kind(kinds)? {
        ask_standing(caps, account, owner, today)?
    } else {
        ask_scheduled(caps, account, owner, today)?
    };
    let t = new.transfer();
    seen.payee(&t.payee_name, &t.payee_iban, &t.purpose);
    show_new(&new);
    confirm("It is a REAL order: real money moves on its date. Send it? [y/N] ")?;
    seen.facts.push(sent_fact(alias, &new, today));

    TAN_ASKED.store(false, Ordering::Relaxed);
    seen.pending = Some(Pending {
        standing: new.standing(),
        date: new.date(),
        taken: false,
    });
    let sent = send(dialog, &new, seen).await;
    let tan = yes(TAN_ASKED.load(Ordering::Relaxed));
    let done = match sent {
        Ok(Some(done)) => done,
        Ok(None) => return Err("cancelled at the payee check".into()),
        Err(e) => {
            // Every other error says that no order was created.
            if !matches!(e, FinTSError::PaymentOutcomeUnknown { .. }) {
                seen.pending = None;
            }
            seen.facts.push(format!(
                "account {alias}: {} failed: {}, TAN needed {tan}",
                new.code(),
                outcome_label(&e)
            ));
            return Err(e.into());
        }
    };
    let created = done.value;
    println!(
        "\nCreated: {:?}, order ID {}",
        created.status,
        created.order_id.as_deref().unwrap_or("(none returned)")
    );
    for notice in &done.notices {
        println!("  notice: {notice}");
    }
    seen.facts.push(format!(
        "account {alias}: {} {:?}, codes [{}], order ID returned {}, payee check {}, TAN needed {tan}",
        new.code(),
        created.status,
        notice_codes(&done.notices),
        yes(created.order_id.is_some()),
        vop_kind(&created.payee_check)
    ));
    // Said now too: the person may stop the run while waiting.
    if let Some(p) = &mut seen.pending {
        p.taken = true;
        p.warn(&blz());
    }
    watch(dialog, account, alias, before, &new, &created, seen).await;
    Ok(())
}
