//! Standing orders and scheduled transfers: the schedule of a standing
//! order, new orders, and the bank's rules for creating, changing and
//! deleting them
//! (docs/standing-orders-design.md, sections 2 and 3). The listing jobs are
//! in `jobs`; these types are re-exported there.
//!
//! The rules come from the BPD (HICDES, HICDNS, HICDLS, HICSES, HICSAS, HICSLS) and are
//! bank-wide: [`Capabilities`](crate::jobs::Capabilities) carries them once.

use jiff::civil::{Date, Weekday};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::codec::RawSegment;
use crate::jobs::{
    CheckedTransfer, Instant, InvalidReason, InvalidTransfer, Transfer, TransferField, VopResult,
};
use crate::protocol::Account;
use crate::types::{Bic, Iban};

use crate::codec::defs::{
    ScheduledChangeParameters1, ScheduledCreateParameters1, ScheduledDeleteParameters1,
    StandingOrderChangeParameters1, StandingOrderCreateParameters1, StandingOrderDeleteParameters1,
};
use crate::codec::{Dig, Num};

/// The day a standing order runs on ("Ausführungstag").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExecutionDay {
    /// Day 1 to 30 of the month.
    Day(u8),
    /// The last day of the month (`99`; also the 31st).
    Ultimo,
    /// k days before the last day: `98` is 1, `97` is 2.
    UltimoMinus(u8),
    /// The weekday of a weekly order (`1` Monday to `7` Sunday).
    Weekday(#[serde(with = "weekday")] Weekday),
}

impl ExecutionDay {
    /// A monthly day code: 1 to 30, 97, 98, 99. `None` for any other.
    pub(crate) fn of_month(code: u64) -> Option<Self> {
        match code {
            1..=30 => Some(Self::Day(code as u8)),
            97 => Some(Self::UltimoMinus(2)),
            98 => Some(Self::UltimoMinus(1)),
            99 => Some(Self::Ultimo),
            _ => None,
        }
    }

    /// A weekly day code: 1 (Monday) to 7 (Sunday).
    pub(crate) fn of_week(code: u64) -> Option<Self> {
        let day = match code {
            1 => Weekday::Monday,
            2 => Weekday::Tuesday,
            3 => Weekday::Wednesday,
            4 => Weekday::Thursday,
            5 => Weekday::Friday,
            6 => Weekday::Saturday,
            7 => Weekday::Sunday,
            _ => return None,
        };
        Some(Self::Weekday(day))
    }
}

/// A lead time in calendar days, both ends inclusive ("Minimale/Maximale
/// Vorlaufzeit").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeadDays {
    pub min: u16,
    pub max: u16,
}

impl LeadDays {
    /// Whether `date` lies in `today` + min to `today` + max.
    fn allows(self, date: Date, today: Date) -> bool {
        let days = (date - today).get_days();
        (i32::from(self.min)..=i32::from(self.max)).contains(&days)
    }
}

/// Which fields of a standing order the bank lets a change touch (HICDNS,
/// the nine "... änderbar" flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangeableFields {
    /// Payee IBAN and BIC (CreditorAccount/Agent).
    pub payee_account: bool,
    /// Payee name (Creditor).
    pub payee_name: bool,
    pub amount: bool,
    /// The purpose (RemittanceInformation).
    pub purpose: bool,
    pub first_execution: bool,
    /// Monthly or weekly (Zeiteinheit).
    pub unit: bool,
    /// Every n months or weeks (Turnus).
    pub interval: bool,
    pub day: bool,
    pub last_execution: bool,
}

/// How a standing order may be changed (HICDNS 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingOrderChangeRules {
    pub fields: ChangeableFields,
    /// How long before its next execution a change must be in.
    pub lead_days: LeadDays,
    /// Allowed monthly intervals ("Turnus in Monaten"), `00` expanded to
    /// 1 to 12.
    pub months: Vec<u8>,
    /// Allowed days of the month ("Ausführungstage pro Monat"), `00`
    /// expanded to every day.
    pub month_days: Vec<ExecutionDay>,
    /// Allowed weekly intervals ("Turnus in Wochen"); empty: no weekly
    /// orders.
    pub weeks: Vec<u8>,
    /// Allowed weekdays ("Ausführungstage pro Woche"), `0` expanded to
    /// all seven; empty without weekly orders.
    #[serde(with = "weekdays")]
    pub week_days: Vec<Weekday>,
}

/// What a new standing order may look like (HICDES 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingOrderCreateRules {
    /// The window the first execution must lie in (today + min to today +
    /// max).
    pub lead_days: LeadDays,
    /// Allowed monthly intervals ("Turnus in Monaten"), `00` expanded to
    /// 1 to 12.
    pub months: Vec<u8>,
    /// Allowed days of the month ("Ausführungstage pro Monat"), `00`
    /// expanded to every day.
    pub month_days: Vec<ExecutionDay>,
    /// Allowed weekly intervals ("Turnus in Wochen"); empty: no weekly
    /// orders.
    pub weeks: Vec<u8>,
    /// Allowed weekdays ("Ausführungstage pro Woche"), `0` expanded to
    /// all seven; empty without weekly orders.
    #[serde(with = "weekdays")]
    pub week_days: Vec<Weekday>,
}

/// The lead time and schedules a bank offers, of the create or the change
/// rules.
struct Offered<'a> {
    lead_days: LeadDays,
    months: &'a [u8],
    month_days: &'a [ExecutionDay],
    weeks: &'a [u8],
    week_days: &'a [Weekday],
}

impl Offered<'_> {
    /// The schedule rules of a new order (`old` is `None`) or of a change:
    /// only what differs from `old` is checked.
    fn check(
        &self,
        s: &Schedule,
        old: Option<&Schedule>,
        today: Date,
    ) -> Result<(), InvalidTransfer> {
        use InvalidReason as R;
        use TransferField as F;
        let every = old.is_none_or(|o| s.every != o.every);
        let day = old.is_none_or(|o| s.day != o.day);
        let first = old.is_none_or(|o| s.first != o.first);
        let last = old.is_none_or(|o| s.last != o.last);
        if every || day {
            let fits = match (s.every, s.day) {
                (Interval::Weeks(_), ExecutionDay::Weekday(_)) => true,
                (Interval::Months(_), ExecutionDay::Weekday(_)) | (Interval::Weeks(_), _) => false,
                (Interval::Months(_), _) => true,
            };
            if !fits {
                return Err(invalid(F::Schedule, R::OffSchedule));
            }
        }
        if every {
            let offered = match s.every {
                Interval::Months(n) => self.months.contains(&n),
                Interval::Weeks(n) => self.weeks.contains(&n),
            };
            if !offered {
                return Err(invalid(F::Schedule, R::NotOffered));
            }
        }
        if day {
            let offered = match s.day {
                ExecutionDay::Weekday(w) => self.week_days.contains(&w),
                day => self.month_days.contains(&day),
            };
            if !offered {
                return Err(invalid(F::Schedule, R::NotOffered));
            }
        }
        // "Erstmals ausführen am" must be a date the unit, interval and day
        // give (Messages D). A change checks it only when it touches one of
        // them: a listed first date may be the bank's next execution, moved
        // to a business day.
        if (first || every || day) && !s.starts_on_schedule() {
            return Err(invalid(F::FirstExecution, R::OffSchedule));
        }
        if first && !self.lead_days.allows(s.first, today) {
            return Err(invalid(F::FirstExecution, R::OutsideLeadTime));
        }
        if last
            && let Some(last) = s.last
            && (last < s.first || last < today)
        {
            return Err(invalid(F::LastExecution, R::OffSchedule));
        }
        Ok(())
    }
}

/// How a standing order may be deleted (HICDLS 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteRules {
    /// How long before its next execution a delete must be in; `None` when
    /// the bank names none.
    pub lead_days: Option<LeadDays>,
}

/// What the bank allows with standing orders. Present when the BPD offers
/// the listing (HICDBS) or creating one (HICDES).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingOrderRules {
    /// HICDES; `None`: creating not offered.
    pub create: Option<StandingOrderCreateRules>,
    /// HICDNS; `None`: changes not offered.
    pub change: Option<StandingOrderChangeRules>,
    /// HICDLS; `None`: deletes not offered.
    pub delete: Option<DeleteRules>,
}

/// What the bank allows with scheduled transfers. Present when the BPD
/// offers the listing (HICSBS) or creating one (HICSES).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledTransferRules {
    /// HICSES: the window a new transfer's execution date must lie in
    /// (today + min to today + max); `None`: creating not offered.
    pub create: Option<LeadDays>,
    /// HICSAS: the window a changed execution date must lie in (today +
    /// min to today + max); `None`: changes not offered.
    pub change: Option<LeadDays>,
    /// HICSLS offered.
    pub delete: bool,
}

/// How often a standing order runs ("Zeiteinheit" and "Turnus").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Interval {
    /// Every n months, 1 to 12.
    Months(u8),
    /// Every n weeks, 1 to 52.
    Weeks(u8),
}

/// When a standing order runs (HICDB "Dauerauftragdetails").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    /// "Erstmals ausführen am". The bank may send a day the month lacks
    /// (the 31st of every month, Formals "vdat"); it is clamped to the
    /// month's last day.
    pub first: Date,
    /// "Letztmals ausführen am"; `None`: until deleted.
    pub last: Option<Date>,
    pub every: Interval,
    pub day: ExecutionDay,
}

impl Schedule {
    /// Whether `first` is an execution day of the schedule: the day of
    /// the month (one past the month's end falls on its last day), the
    /// ultimo codes, or the weekday.
    pub fn starts_on_schedule(&self) -> bool {
        let open = Schedule {
            last: None,
            ..*self
        };
        open.next_on_or_after(self.first) == Some(self.first)
    }

    /// The first execution on or after `today`: `None` when `last` has
    /// passed or `day` does not fit `every` (a weekday for a monthly
    /// order).
    ///
    /// The date is the nominal one, from the schedule alone: it is not
    /// moved to the next business day (the library has no bank calendar),
    /// so show it as approximate. Monthly: the month of `first` plus k × n
    /// months, on `day` (a day past the month's end falls on its last
    /// day), from `first` on. Weekly: the first `day` on or after `first`,
    /// then every 7 × n days.
    pub fn next_on_or_after(&self, today: Date) -> Option<Date> {
        let from = today.max(self.first);
        let next = match (self.every, self.day) {
            (Interval::Months(n), day) if n > 0 && !matches!(day, ExecutionDay::Weekday(_)) => {
                let n = i32::from(n);
                let month_index = |d: Date| i32::from(d.year()) * 12 + i32::from(d.month()) - 1;
                let base = month_index(self.first);
                // The cycle at or just before `from`, then the next ones.
                let mut k = ((month_index(from) - base) / n - 1).max(0);
                loop {
                    let m = base + k * n;
                    let year = i16::try_from(m.div_euclid(12)).ok()?;
                    let start = Date::new(year, (m.rem_euclid(12) + 1) as i8, 1).ok()?;
                    let candidate = on_day(start, day)?;
                    if candidate >= from {
                        break candidate;
                    }
                    k += 1;
                }
            }
            (Interval::Weeks(n), ExecutionDay::Weekday(w)) if n > 0 => {
                let offset = (w.to_monday_zero_offset()
                    - self.first.weekday().to_monday_zero_offset())
                .rem_euclid(7);
                let start = self
                    .first
                    .checked_add(jiff::Span::new().days(offset))
                    .ok()?;
                let step = i64::from(n) * 7;
                let behind = (from - start).get_days().max(0);
                let k = (i64::from(behind) + step - 1) / step;
                start.checked_add(jiff::Span::new().days(k * step)).ok()?
            }
            _ => return None,
        };
        match self.last {
            Some(last) if next > last => None,
            _ => Some(next),
        }
    }
}

/// `day` in the month that starts on `start`.
fn on_day(start: Date, day: ExecutionDay) -> Option<Date> {
    let last = start.last_of_month();
    match day {
        ExecutionDay::Day(d) => start.with().day(d.min(last.day() as u8) as i8).build().ok(),
        ExecutionDay::Ultimo => Some(last),
        ExecutionDay::UltimoMinus(k) => last.checked_sub(jiff::Span::new().days(k)).ok(),
        ExecutionDay::Weekday(_) => None,
    }
}

/// A standing order's next execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextExecution {
    pub date: Date,
    /// `true`: computed by [`Schedule::next_on_or_after`], not sent by the
    /// bank, and so nominal (not moved to a business day).
    pub computed: bool,
}

/// The one credit transfer inside a listed order's pain.001.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payment {
    pub payee_name: String,
    pub payee_iban: Iban,
    pub payee_bic: Option<Bic>,
    /// In EUR.
    pub amount: Decimal,
    /// `RmtInf/Ustrd`; may be empty.
    pub purpose: String,
    /// `None` for `NOTPROVIDED`.
    pub end_to_end_id: Option<String>,
}

/// What a later change or delete of a listed order must repeat: the pain
/// descriptor the bank listed it with, the debtor name of its pain.001
/// (Messages C.10.2.3.2, C.10.2.2.2), and a standing order's first date as
/// sent (`JJJJMMTT`, possibly a day the month lacks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OrderSource {
    pub descriptor: String,
    pub debtor_name: String,
    pub first_as_sent: Option<String>, // HICDB only
    /// The purpose came as `Strd` (a creditor reference).
    pub structured_purpose: bool,
}

impl OrderSource {
    /// Refuses to send an order whose structured purpose would go out as
    /// free text.
    fn resendable(&self) -> Result<(), InvalidTransfer> {
        if self.structured_purpose {
            return Err(invalid(
                TransferField::Purpose,
                InvalidReason::StructuredPurpose,
            ));
        }
        Ok(())
    }
}

/// A standing order as the bank lists it (HICDB): as it runs next, also
/// while suspended.
///
/// Holds payee data: store it as carefully as a
/// [`PausedDialog`](crate::jobs::PausedDialog).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StandingOrder {
    pub account: Account,
    /// "Auftragsidentifikation"; `None`: the bank gave none, and the order
    /// cannot be changed or deleted.
    pub order_id: Option<String>,
    pub payment: Payment,
    pub schedule: Schedule,
    /// The bank's next date when its pain.001 carries one, else computed;
    /// `None` when the schedule has ended.
    pub next_execution: Option<NextExecution>,
    /// HICDB "Aussetzung" present.
    pub suspended: bool,
    /// HICDB "Auftrag änderbar"; `None`: not sent.
    pub changeable: Option<bool>,
    /// HICDB "Auftrag löschbar"; `None`: not sent.
    pub deletable: Option<bool>,
    pub(crate) source: OrderSource,
}

/// A scheduled transfer as the bank lists it (HICSB).
///
/// Holds payee data: store it as carefully as a
/// [`PausedDialog`](crate::jobs::PausedDialog).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTransfer {
    pub account: Account,
    /// "Auftragsidentifikation"; `None`: the bank gave none.
    pub order_id: Option<String>,
    pub payment: Payment,
    /// The pain.001 `ReqdExctnDt`.
    pub execution_date: Date,
    /// HICSB "Auftrag änderbar"; `None`: not sent.
    pub changeable: Option<bool>,
    /// HICSB "Auftrag löschbar"; `None`: not sent.
    pub deletable: Option<bool>,
    pub(crate) source: OrderSource,
}

impl ScheduledTransfer {
    /// An edit of this order with every field as listed: change some and
    /// pass it to [`change_scheduled_transfer`](crate::jobs::change_scheduled_transfer).
    /// The edit keeps the order ID, account and listed pain.001 version,
    /// so they cannot be paired wrongly (Messages C.10.2.2.2: every field
    /// is sent as the order is to run, not only the changed ones).
    pub fn edit(&self) -> ScheduledTransferEdit {
        ScheduledTransferEdit {
            payment: PaymentEdit::of(&self.payment),
            execution_date: self.execution_date,
            order: self.clone(),
        }
    }

    /// Whether the bank lets this order be deleted, by `rules` and the
    /// order's own flag; nothing is sent. A missing "Auftrag löschbar"
    /// leaves it to `rules` (Messages C.10.2.2.3: the flag is optional).
    pub fn check_delete(&self, rules: &ScheduledTransferRules) -> Result<(), InvalidTransfer> {
        use InvalidReason as R;
        let refuse = |reason| Err(invalid(TransferField::OrderId, reason));
        if self.order_id.is_none() {
            return refuse(R::Missing);
        }
        if self.deletable == Some(false) {
            return refuse(R::NotChangeable);
        }
        if !rules.delete {
            return refuse(R::NotOffered);
        }
        Ok(())
    }

    /// The listed order checked for an HKCSL that carries the order data:
    /// every field as listed, unchecked but IBAN and BIC.
    pub(crate) fn checked_as_listed(
        &self,
        upd_holder: Option<&str>,
    ) -> Result<CheckedTransfer, InvalidTransfer> {
        self.source.resendable()?;
        let listed = self.as_transfer(&PaymentEdit::of(&self.payment));
        listed.check_against(&listed, upd_holder)
    }

    /// The order as a [`Transfer`] to build a pain.001 from: the listed
    /// debtor name, payment and end-to-end ID.
    pub(crate) fn as_transfer(&self, payment: &PaymentEdit) -> Transfer {
        transfer_of(&self.account, &self.source, &self.payment, payment)
    }

    /// The pain.001 descriptor the order was listed with.
    pub(crate) fn descriptor(&self) -> &str {
        &self.source.descriptor
    }
}

/// The payment of an order as the caller edits it: what its pain.001
/// carries. Checked as a [`Transfer`] is (SEPA text set, lengths, IBAN,
/// BIC, amount).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentEdit {
    /// At most 70 characters of the SEPA text set.
    pub payee_name: String,
    /// Spaces and lower case are accepted.
    pub payee_iban: String,
    /// `None`: IBAN-only.
    pub payee_bic: Option<String>,
    /// EUR, greater than zero, at most two decimals.
    pub amount: Decimal,
    /// At most 140 characters of the SEPA text set; may be empty.
    pub purpose: String,
}

impl PaymentEdit {
    fn of(p: &Payment) -> Self {
        Self {
            payee_name: p.payee_name.clone(),
            payee_iban: p.payee_iban.as_str().to_string(),
            payee_bic: p.payee_bic.as_ref().map(|b| b.as_str().to_string()),
            amount: p.amount,
            purpose: p.purpose.clone(),
        }
    }
}

impl PaymentEdit {
    /// The payee account differs from `listed`: IBAN or BIC, compared
    /// without spaces and case.
    fn account_differs(&self, listed: &Payment) -> bool {
        let norm = |t: &str| t.replace(' ', "").to_ascii_uppercase();
        norm(&self.payee_iban) != listed.payee_iban.as_str()
            || self.payee_bic.as_deref().map(norm).as_deref()
                != listed.payee_bic.as_ref().map(Bic::as_str)
    }
}

impl StandingOrder {
    /// An edit of this order with every field as listed: change some and
    /// pass it to [`change_standing_order`](crate::jobs::change_standing_order).
    /// The edit keeps the order ID, account, listed pain.001 version and
    /// the first date as the bank sent it (Messages C.10.2.3.2: every
    /// field is sent as the order is to run).
    pub fn edit(&self) -> StandingOrderEdit {
        StandingOrderEdit {
            payment: PaymentEdit::of(&self.payment),
            schedule: self.schedule,
            order: self.clone(),
        }
    }

    /// The fields a change may touch: the bank's HICDNS flags; none when
    /// the bank offers no change, the order says "Auftrag änderbar" `N`
    /// (special kinds of order may be deleted but not changed) or has no
    /// order ID. Nothing is sent.
    pub fn editable(&self, rules: &StandingOrderRules) -> ChangeableFields {
        match &rules.change {
            Some(c) if self.order_id.is_some() && self.changeable != Some(false) => c.fields,
            _ => ChangeableFields::default(),
        }
    }

    /// Whether the bank lets this order be deleted, by `rules` and the
    /// order's own flag; nothing is sent. A missing "Auftrag löschbar"
    /// leaves it to `rules`. An order without order ID is refused: the
    /// library deletes by ID. The HICDLS lead time is left to the bank
    /// (a delete inside it may apply after the next execution).
    pub fn check_delete(&self, rules: &StandingOrderRules) -> Result<(), InvalidTransfer> {
        use InvalidReason as R;
        let refuse = |reason| Err(invalid(TransferField::OrderId, reason));
        if self.order_id.is_none() {
            return refuse(R::Missing);
        }
        if self.deletable == Some(false) {
            return refuse(R::NotChangeable);
        }
        if rules.delete.is_none() {
            return refuse(R::NotOffered);
        }
        Ok(())
    }

    /// The listed order checked for an HKCDL that carries the order data:
    /// every field as listed, unchecked but IBAN and BIC.
    pub(crate) fn checked_as_listed(
        &self,
        upd_holder: Option<&str>,
    ) -> Result<CheckedTransfer, InvalidTransfer> {
        self.source.resendable()?;
        let listed = self.as_transfer(&PaymentEdit::of(&self.payment));
        listed.check_against(&listed, upd_holder)
    }

    /// The order as a [`Transfer`] to build a pain.001 from.
    pub(crate) fn as_transfer(&self, payment: &PaymentEdit) -> Transfer {
        transfer_of(&self.account, &self.source, &self.payment, payment)
    }

    /// The pain.001 descriptor the order was listed with.
    pub(crate) fn descriptor(&self) -> &str {
        &self.source.descriptor
    }

    /// The listed "Dauerauftragdetails", for HKCDL.
    pub(crate) fn listed_details(&self) -> OrderDetails {
        OrderDetails::of(&self.schedule, self.source.first_as_sent.as_deref())
    }
}

/// A change of a listed standing order: from [`StandingOrder::edit`],
/// with the public fields changed as the order is to run.
///
/// Holds payee data: store it as carefully as a
/// [`PausedDialog`](crate::jobs::PausedDialog).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StandingOrderEdit {
    pub payment: PaymentEdit,
    pub schedule: Schedule,
    order: StandingOrder,
}

impl StandingOrderEdit {
    /// The listed order this edit changes.
    pub fn order(&self) -> &StandingOrder {
        &self.order
    }

    /// Check the edit against the bank's rules before contact; the job
    /// runs it too, and nothing is sent on an error. Only what the caller
    /// changed is checked (a listed value is the bank's):
    ///
    /// - the order needs an order ID, must not say "Auftrag änderbar" `N`,
    ///   and the bank must offer HKCDN;
    /// - each changed field must be one HICDNS lets change
    ///   (`NotChangeable` on that field);
    /// - a changed interval or day must be in the HICDNS lists
    ///   (`NotOffered`), and fit the unit (`OffSchedule`);
    /// - a changed first date must lie in the HICDNS lead time from
    ///   `today` (Messages D ties the lead time to "Erstmals ausführen
    ///   am");
    /// - a changed last date must not lie before the first or before
    ///   `today` (`OffSchedule`);
    /// - a changed payment field is checked as for a [`Transfer`].
    pub fn check(&self, rules: &StandingOrderRules, today: Date) -> Result<(), InvalidTransfer> {
        self.check_rules(rules, today)?;
        self.checked_payment(None).map(|_| ())
    }

    /// The rules of [`check`](Self::check) without the payment fields.
    pub(crate) fn check_rules(
        &self,
        rules: &StandingOrderRules,
        today: Date,
    ) -> Result<(), InvalidTransfer> {
        use InvalidReason as R;
        use TransferField as F;
        let listed = &self.order;
        if listed.order_id.is_none() {
            return Err(invalid(F::OrderId, R::Missing));
        }
        if listed.changeable == Some(false) {
            return Err(invalid(F::OrderId, R::NotChangeable));
        }
        let Some(change) = &rules.change else {
            return Err(invalid(F::OrderId, R::NotOffered));
        };
        let may = change.fields;
        let (p, was) = (&self.payment, &listed.payment);
        let (s, old) = (&self.schedule, &listed.schedule);
        let unit = |i: Interval| matches!(i, Interval::Weeks(_));
        let changed = [
            (p.account_differs(was), may.payee_account, F::PayeeIban),
            (p.payee_name != was.payee_name, may.payee_name, F::PayeeName),
            (p.amount != was.amount, may.amount, F::Amount),
            (p.purpose != was.purpose, may.purpose, F::Purpose),
            (s.first != old.first, may.first_execution, F::FirstExecution),
            (unit(s.every) != unit(old.every), may.unit, F::Schedule),
            (
                unit(s.every) == unit(old.every) && s.every != old.every,
                may.interval,
                F::Schedule,
            ),
            (s.day != old.day, may.day, F::Schedule),
            (s.last != old.last, may.last_execution, F::LastExecution),
        ];
        if let Some((_, _, field)) = changed.iter().find(|(c, allowed, _)| *c && !allowed) {
            return Err(invalid(*field, R::NotChangeable));
        }
        Offered {
            lead_days: change.lead_days,
            months: &change.months,
            month_days: &change.month_days,
            weeks: &change.weeks,
            week_days: &change.week_days,
        }
        .check(s, Some(old), today)
    }

    /// The payment checked for HKCDN: only the fields that differ from
    /// the listed order.
    pub(crate) fn checked_payment(
        &self,
        upd_holder: Option<&str>,
    ) -> Result<CheckedTransfer, InvalidTransfer> {
        self.order.source.resendable()?;
        let listed = self
            .order
            .as_transfer(&PaymentEdit::of(&self.order.payment));
        self.order
            .as_transfer(&self.payment)
            .check_against(&listed, upd_holder)
    }

    /// "Dauerauftragdetails" as the order is to run: the first date as
    /// the bank sent it while unchanged (it may be a day the month lacks).
    pub(crate) fn details(&self) -> OrderDetails {
        let as_sent = (self.schedule.first == self.order.schedule.first)
            .then_some(self.order.source.first_as_sent.as_deref())
            .flatten();
        OrderDetails::of(&self.schedule, as_sent)
    }
}

/// "Dauerauftragdetails" as sent with HKCDE, HKCDN or HKCDL: plain data, so it
/// survives a freeze. Dates are `JJJJMMTT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OrderDetails {
    pub first: String,
    /// `M` or `W`.
    pub unit: String,
    pub interval: u8,
    /// 1–30, 97–99 for a monthly order; 1–7 for a weekly one.
    pub day: u8,
    pub last: Option<String>,
}

impl OrderDetails {
    pub(crate) fn of(s: &Schedule, first_as_sent: Option<&str>) -> Self {
        let ymd = |d: Date| d.strftime("%Y%m%d").to_string();
        let (unit, interval) = match s.every {
            Interval::Months(n) => ("M", n),
            Interval::Weeks(n) => ("W", n),
        };
        let day = match s.day {
            ExecutionDay::Day(d) => d,
            ExecutionDay::Ultimo => 99,
            ExecutionDay::UltimoMinus(k) => 99 - k,
            ExecutionDay::Weekday(w) => w.to_monday_one_offset() as u8,
        };
        Self {
            first: first_as_sent.map_or_else(|| ymd(s.first), str::to_string),
            unit: unit.into(),
            interval,
            day,
            last: s.last.map(ymd),
        }
    }
}

/// A listed order as a [`Transfer`]: the listed debtor name and end-to-end
/// ID, the payment as edited.
fn transfer_of(
    account: &Account,
    source: &OrderSource,
    listed: &Payment,
    payment: &PaymentEdit,
) -> Transfer {
    let debtor = Some(source.debtor_name.clone()).filter(|n| !n.trim().is_empty());
    Transfer {
        from: account.clone(),
        debtor_name: debtor,
        payee_name: payment.payee_name.clone(),
        payee_iban: payment.payee_iban.clone(),
        payee_bic: payment.payee_bic.clone(),
        amount: payment.amount,
        purpose: payment.purpose.clone(),
        end_to_end_id: listed.end_to_end_id.clone(),
        instant: Instant::No,
    }
}

/// A standing order to create (with
/// [`create_standing_order`](crate::jobs::create_standing_order)): the
/// [`Transfer`] of one execution and the schedule it runs on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewStandingOrder {
    /// Goes out as a standard transfer: [`Instant::Prefer`] is as
    /// [`Instant::No`], [`Instant::Require`] is refused.
    pub transfer: Transfer,
    /// `first` must lie in the bank's lead time (HICDES); `last` is `None`
    /// for an order that runs until deleted.
    pub schedule: Schedule,
}

impl NewStandingOrder {
    /// Check the order before contact; the job runs it too, and nothing is
    /// sent on an error:
    ///
    /// - the bank must offer HKCDE (`Schedule: NotOffered`);
    /// - the day must fit the unit (`OffSchedule`), and the interval and
    ///   day must be in the HICDES lists (`NotOffered`);
    /// - the first date must be an execution day of the schedule
    ///   (`OffSchedule`) and lie in the lead time from `today`;
    /// - a last date must not lie before the first (`OffSchedule`); it
    ///   need not be an execution day;
    /// - the payment must pass [`Transfer::check`] (which takes
    ///   `upd_holder`).
    pub fn check(
        &self,
        rules: &StandingOrderRules,
        today: Date,
        upd_holder: Option<&str>,
    ) -> Result<CheckedTransfer, InvalidTransfer> {
        use InvalidReason as R;
        use TransferField as F;
        let Some(create) = &rules.create else {
            return Err(invalid(F::Schedule, R::NotOffered));
        };
        Offered {
            lead_days: create.lead_days,
            months: &create.months,
            month_days: &create.month_days,
            weeks: &create.weeks,
            week_days: &create.week_days,
        }
        .check(&self.schedule, None, today)?;
        if self.transfer.instant == Instant::Require {
            return Err(invalid(F::Instant, R::NotOffered));
        }
        self.transfer.check(upd_holder)
    }
}

/// A scheduled transfer to create (with
/// [`create_scheduled_transfer`](crate::jobs::create_scheduled_transfer)):
/// a [`Transfer`] and the day the bank is to run it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewScheduledTransfer {
    /// Goes out as a standard transfer: [`Instant::Prefer`] is as
    /// [`Instant::No`], [`Instant::Require`] is refused.
    pub transfer: Transfer,
    /// Today + min to today + max days of the bank's lead time (HICSES).
    pub execution_date: Date,
}

impl NewScheduledTransfer {
    /// Check the order before contact; the job runs it too, and nothing is
    /// sent on an error. The bank must offer HKCSE, the execution date
    /// must lie in its lead time from `today`, and the payment must pass
    /// [`Transfer::check`] (which takes `upd_holder`).
    pub fn check(
        &self,
        rules: &ScheduledTransferRules,
        today: Date,
        upd_holder: Option<&str>,
    ) -> Result<CheckedTransfer, InvalidTransfer> {
        use InvalidReason as R;
        use TransferField as F;
        let Some(lead) = rules.create else {
            return Err(invalid(F::ExecutionDate, R::NotOffered));
        };
        if !lead.allows(self.execution_date, today) {
            return Err(invalid(F::ExecutionDate, R::OutsideLeadTime));
        }
        if self.transfer.instant == Instant::Require {
            return Err(invalid(F::Instant, R::NotOffered));
        }
        self.transfer.check(upd_holder)
    }
}

/// A change of a listed scheduled transfer: from
/// [`ScheduledTransfer::edit`], with the public fields changed as the
/// order is to run.
///
/// Holds payee data: store it as carefully as a
/// [`PausedDialog`](crate::jobs::PausedDialog).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTransferEdit {
    pub payment: PaymentEdit,
    /// The new execution date: today + min to today + max days of the
    /// bank's lead time (HICSAS).
    pub execution_date: Date,
    order: ScheduledTransfer,
}

impl ScheduledTransferEdit {
    /// The listed order this edit changes.
    pub fn order(&self) -> &ScheduledTransfer {
        &self.order
    }

    /// Check the edit against the bank's rules before contact; the job
    /// runs it too, and nothing is sent on an error. The order needs an
    /// order ID and must not say "Auftrag änderbar" `N` (a missing flag
    /// leaves it to `rules`); the bank must offer HKCSA; the execution
    /// date must lie in its lead time from `today`; a payment field the
    /// caller changed is checked as for a [`Transfer`], a field left as
    /// listed is not (the bank stored it).
    pub fn check(
        &self,
        rules: &ScheduledTransferRules,
        today: Date,
    ) -> Result<(), InvalidTransfer> {
        self.check_rules(rules, today)?;
        self.checked_payment(None).map(|_| ())
    }

    /// The payment checked for HKCSA: only the fields that differ from
    /// the listed order (a listed field is the bank's, unchecked).
    pub(crate) fn checked_payment(
        &self,
        upd_holder: Option<&str>,
    ) -> Result<CheckedTransfer, InvalidTransfer> {
        self.order.source.resendable()?;
        let listed = self
            .order
            .as_transfer(&PaymentEdit::of(&self.order.payment));
        self.order
            .as_transfer(&self.payment)
            .check_against(&listed, upd_holder)
    }

    /// The rules of [`check`](Self::check) without the payment fields.
    pub(crate) fn check_rules(
        &self,
        rules: &ScheduledTransferRules,
        today: Date,
    ) -> Result<(), InvalidTransfer> {
        use InvalidReason as R;
        use TransferField as F;
        if self.order.order_id.is_none() {
            return Err(invalid(F::OrderId, R::Missing));
        }
        if self.order.changeable == Some(false) {
            return Err(invalid(F::OrderId, R::NotChangeable));
        }
        let Some(lead) = rules.change else {
            return Err(invalid(F::OrderId, R::NotOffered));
        };
        if !lead.allows(self.execution_date, today) {
            return Err(invalid(F::ExecutionDate, R::OutsideLeadTime));
        }
        Ok(())
    }
}

/// How the bank took a new order, a change or a delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    /// Taken for processing (`0010`, or `3076` without `0020`); for a
    /// delete, "zur Löschung vorgemerkt".
    Accepted,
    /// Done (`0020`); for a new order, "zur Ausführung vorgemerkt": the
    /// bank holds it, the money moves on its date.
    Executed,
}

/// The value of a create job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderCreated {
    /// HICSE or HICDE "Auftragsidentifikation"; `None` when the bank did
    /// not name it. The listing may have a different one (DKB), so find the
    /// order there by `end_to_end_id` and delete it with the listed ID. A
    /// new order may be missing from listings for a while (DKB: about a
    /// minute), and its dates may be listed changed.
    pub order_id: Option<String>,
    /// `EndToEndId` as sent (generated when the transfer gave none).
    pub end_to_end_id: String,
    pub status: OrderStatus,
    /// What the bank reported for the payee; `None` when no HKVPP was sent.
    pub payee_check: Option<VopResult>,
}

/// The value of a change job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderChanged {
    /// HICSA "Auftragsidentifikation": the new one when the bank assigned
    /// one, else the one sent.
    pub order_id: String,
    /// HICSA "Auftragsidentifikation alt", when the bank sent it.
    pub previous_order_id: Option<String>,
    pub status: OrderStatus,
    /// What the bank reported for the payee; `None` when no HKVPP was sent.
    pub payee_check: Option<VopResult>,
}

/// The value of a delete job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderDeleted {
    /// The order ID that was deleted.
    pub order_id: String,
    pub status: OrderStatus,
}

fn invalid(field: TransferField, reason: InvalidReason) -> InvalidTransfer {
    InvalidTransfer { field, reason }
}

/// An order the bank listed that could not be read: its segment and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnreadableOrder {
    pub segment: RawSegment,
    pub error: String,
}

/// The orders of one account.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listing<T> {
    pub orders: Vec<T>,
    /// Orders whose segment, details or pain.001 did not parse; the others
    /// are still in `orders`.
    pub unreadable: Vec<UnreadableOrder>,
}

/// HICDLS parameters as the BPD keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StandingOrderDeleteParams {
    pub lead_days: LeadDays,
    /// "Löschung terminierbar".
    pub scheduled: bool,
    /// "Senden der Auftragsdaten erforderlich".
    pub order_data_required: bool,
}

/// HICSLS parameters as the BPD keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ScheduledDeleteParams {
    /// "Senden der Auftragsdaten erforderlich".
    pub order_data_required: bool,
}

/// HICDBS and HICSBS parameters as the BPD keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OrderListParams {
    /// "Eingabe Anzahl Einträge erlaubt".
    pub max_entries_allowed: bool,
    /// "Zeitraum möglich" (HICSBS only; `false` for HICDBS).
    pub period_allowed: bool,
}

/// A weekday serialised as its ISO number, 1 (Monday) to 7 (Sunday).
mod weekday {
    use jiff::civil::Weekday;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(w: &Weekday, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i8(w.to_monday_one_offset())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Weekday, D::Error> {
        let n = i8::deserialize(d)?;
        Weekday::from_monday_one_offset(n).map_err(D::Error::custom)
    }
}

/// A list of weekdays, serialised as ISO numbers.
mod weekdays {
    use jiff::civil::Weekday;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(w: &[Weekday], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(w.iter().map(|w| w.to_monday_one_offset()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Weekday>, D::Error> {
        Vec::<i8>::deserialize(d)?
            .into_iter()
            .map(|n| Weekday::from_monday_one_offset(n).map_err(D::Error::custom))
            .collect()
    }
}

fn num16(n: Num) -> u16 {
    u16::try_from(n.value()).unwrap_or(u16::MAX)
}

fn lead(min: Num, max: Num) -> LeadDays {
    LeadDays {
        min: num16(min),
        max: num16(max),
    }
}

/// Two-digit codes of a `dig` list; a trailing odd digit is dropped.
fn pairs(d: &Dig) -> impl Iterator<Item = u64> + '_ {
    d.as_str()
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|c| std::str::from_utf8(c).ok()?.parse().ok())
}

/// Intervals of a "Turnus in Monaten/Wochen" list: `00` is 1 to `all`;
/// codes outside 1 to `all` are dropped.
fn intervals(d: &Dig, all: u8) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for code in pairs(d) {
        match code {
            0 => out.extend(1..=all),
            c if (1..=u64::from(all)).contains(&c) => out.push(c as u8),
            _ => {}
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn month_days(d: &Dig) -> Vec<ExecutionDay> {
    let mut codes: Vec<u64> = Vec::new();
    for code in pairs(d) {
        match code {
            0 => codes.extend((1..=30).chain(97..=99)),
            c => codes.push(c),
        }
    }
    codes.sort_unstable();
    codes.dedup();
    codes
        .into_iter()
        .filter_map(ExecutionDay::of_month)
        .collect()
}

fn week_days(d: &Dig) -> Vec<Weekday> {
    let mut codes: Vec<u64> = Vec::new();
    for b in d.as_str().bytes() {
        match b {
            b'0' => codes.extend(1..=7),
            b'1'..=b'7' => codes.push(u64::from(b - b'0')),
            _ => {}
        }
    }
    codes.sort_unstable();
    codes.dedup();
    codes
        .into_iter()
        .filter_map(|c| match ExecutionDay::of_week(c) {
            Some(ExecutionDay::Weekday(w)) => Some(w),
            _ => None,
        })
        .collect()
}

/// "Turnus in Wochen" and "Ausführungstage pro Woche"; no weekdays without
/// weekly intervals.
fn weekly(weeks: Option<&Dig>, days: Option<&Dig>) -> (Vec<u8>, Vec<Weekday>) {
    let weeks = weeks.map(|w| intervals(w, 52)).unwrap_or_default();
    let days = match (days, weeks.is_empty()) {
        (Some(d), false) => week_days(d),
        _ => Vec::new(),
    };
    (weeks, days)
}

pub(crate) fn create_rules(p: &StandingOrderCreateParameters1) -> StandingOrderCreateRules {
    let (weeks, week_days) = weekly(p.weeks.as_ref(), p.week_days.as_ref());
    StandingOrderCreateRules {
        lead_days: lead(p.min_lead, p.max_lead),
        months: intervals(&p.months, 12),
        month_days: month_days(&p.month_days),
        weeks,
        week_days,
    }
}

pub(crate) fn change_rules(p: &StandingOrderChangeParameters1) -> StandingOrderChangeRules {
    let (weeks, week_days) = weekly(p.weeks.as_ref(), p.week_days.as_ref());
    StandingOrderChangeRules {
        fields: ChangeableFields {
            payee_account: p.payee_account.value(),
            payee_name: p.payee_name.value(),
            amount: p.amount.value(),
            purpose: p.purpose.value(),
            first_execution: p.first_execution.value(),
            unit: p.unit.value(),
            interval: p.interval.value(),
            day: p.day.value(),
            last_execution: p.last_execution.value(),
        },
        lead_days: lead(p.min_lead, p.max_lead),
        months: intervals(&p.months, 12),
        month_days: month_days(&p.month_days),
        weeks,
        week_days,
    }
}

pub(crate) fn standing_delete(p: &StandingOrderDeleteParameters1) -> StandingOrderDeleteParams {
    StandingOrderDeleteParams {
        lead_days: lead(p.min_lead, p.max_lead),
        scheduled: p.scheduled_delete.value(),
        order_data_required: p.order_data_required.value(),
    }
}

pub(crate) fn scheduled_create(p: &ScheduledCreateParameters1) -> LeadDays {
    lead(p.min_lead, p.max_lead)
}

pub(crate) fn scheduled_change(p: &ScheduledChangeParameters1) -> LeadDays {
    lead(p.min_lead, p.max_lead)
}

pub(crate) fn scheduled_delete(p: &ScheduledDeleteParameters1) -> ScheduledDeleteParams {
    ScheduledDeleteParams {
        order_data_required: p.order_data_required.value(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dig(s: &str) -> Dig {
        Dig::new(s).unwrap()
    }

    /// A listed order whose purpose came as `Strd` is not sent again:
    /// neither changed nor deleted with its order data.
    #[test]
    fn structured_purpose_is_not_resent() {
        use jiff::civil::date;
        let account = crate::Account::new("DE02120300000000202051", "BYLADEM1001").unwrap();
        let payment = Payment {
            payee_name: "Test Payee".into(),
            payee_iban: Iban::new("DE45876543210000000042"),
            payee_bic: None,
            amount: Decimal::new(100, 2),
            purpose: "RF18539007547034".into(),
            end_to_end_id: None,
        };
        let source = OrderSource {
            descriptor: "urn:iso:std:iso:20022:tech:xsd:pain.001.001.09".into(),
            debtor_name: "Test Debtor".into(),
            first_as_sent: None,
            structured_purpose: true,
        };
        let order = StandingOrder {
            account: account.clone(),
            order_id: Some("ID-1".into()),
            payment: payment.clone(),
            schedule: Schedule {
                first: date(2027, 1, 15),
                last: None,
                every: Interval::Months(1),
                day: ExecutionDay::Day(15),
            },
            next_execution: None,
            suspended: false,
            changeable: None,
            deletable: None,
            source: source.clone(),
        };
        let mut edit = order.edit();
        edit.payment.amount = Decimal::new(101, 2);
        let refused = edit.checked_payment(None).unwrap_err();
        assert_eq!(
            (refused.field, refused.reason),
            (TransferField::Purpose, InvalidReason::StructuredPurpose)
        );
        assert!(order.checked_as_listed(None).is_err());
        let transfer = ScheduledTransfer {
            account,
            order_id: Some("ID-2".into()),
            payment,
            execution_date: date(2027, 1, 15),
            changeable: None,
            deletable: None,
            source,
        };
        assert!(transfer.edit().checked_payment(None).is_err());
        assert!(transfer.checked_as_listed(None).is_err());
    }

    /// A first date on the schedule: the day of the month, a short month's
    /// last day for a later day, the ultimo codes, the weekday.
    #[test]
    fn first_date_on_schedule() {
        use jiff::civil::{Weekday, date};
        let on = |first, every, day| {
            Schedule {
                first,
                last: None,
                every,
                day,
            }
            .starts_on_schedule()
        };
        let m = Interval::Months(1);
        assert!(on(date(2027, 3, 15), m, ExecutionDay::Day(15)));
        assert!(!on(date(2027, 3, 17), m, ExecutionDay::Day(15)));
        assert!(on(date(2027, 2, 28), m, ExecutionDay::Day(30)));
        assert!(!on(date(2027, 2, 27), m, ExecutionDay::Day(30)));
        assert!(on(date(2027, 2, 28), m, ExecutionDay::Ultimo));
        assert!(on(date(2027, 4, 28), m, ExecutionDay::UltimoMinus(2)));
        assert!(!on(date(2027, 4, 30), m, ExecutionDay::UltimoMinus(1)));
        let w = Interval::Weeks(2);
        assert!(on(
            date(2027, 3, 15),
            w,
            ExecutionDay::Weekday(Weekday::Monday)
        ));
        assert!(!on(
            date(2027, 3, 16),
            w,
            ExecutionDay::Weekday(Weekday::Monday)
        ));
        assert!(!on(
            date(2027, 3, 15),
            m,
            ExecutionDay::Weekday(Weekday::Monday)
        ));
    }

    /// "Dauerauftragdetails" as sent: day codes 97–99, weekdays 1–7, the
    /// first date as the bank sent it (a 31st the month lacks).
    #[test]
    fn order_details_codes() {
        use jiff::civil::date;
        let schedule = |every, day| Schedule {
            first: date(2027, 2, 28),
            last: Some(date(2027, 12, 31)),
            every,
            day,
        };
        let d = OrderDetails::of(&schedule(Interval::Months(1), ExecutionDay::Ultimo), None);
        assert_eq!(
            (
                d.first.as_str(),
                d.unit.as_str(),
                d.interval,
                d.day,
                d.last.as_deref()
            ),
            ("20270228", "M", 1, 99, Some("20271231"))
        );
        let d = OrderDetails::of(
            &schedule(Interval::Months(3), ExecutionDay::UltimoMinus(2)),
            Some("20270231"),
        );
        assert_eq!((d.first.as_str(), d.day), ("20270231", 97));
        let d = OrderDetails::of(
            &schedule(Interval::Weeks(2), ExecutionDay::Weekday(Weekday::Sunday)),
            None,
        );
        assert_eq!((d.unit.as_str(), d.interval, d.day), ("W", 2, 7));
    }

    #[test]
    fn interval_lists_expand_00() {
        assert_eq!(intervals(&dig("0102030612"), 12), [1, 2, 3, 6, 12]);
        assert_eq!(intervals(&dig("00"), 12), (1..=12).collect::<Vec<_>>());
        assert_eq!(intervals(&dig("0113"), 12), [1], "13 months is no interval");
        assert_eq!(intervals(&dig("00"), 52).len(), 52);
    }

    #[test]
    fn month_days_read_ultimo_codes() {
        use ExecutionDay::*;
        assert_eq!(
            month_days(&dig("01101520259899")),
            [
                Day(1),
                Day(10),
                Day(15),
                Day(20),
                Day(25),
                UltimoMinus(1),
                Ultimo
            ]
        );
        let all = month_days(&dig("00"));
        assert_eq!(all.len(), 33);
        assert_eq!(all[29..], [Day(30), UltimoMinus(2), UltimoMinus(1), Ultimo]);
        assert_eq!(month_days(&dig("3196")), [], "31 and 96 are not codes");
    }

    #[test]
    fn week_days_expand_0() {
        use Weekday::*;
        assert_eq!(
            week_days(&dig("12345")),
            [Monday, Tuesday, Wednesday, Thursday, Friday]
        );
        assert_eq!(week_days(&dig("0")).len(), 7);
        assert_eq!(week_days(&dig("89")), []);
    }

    #[test]
    fn weekdays_serialise_as_iso_numbers() {
        let day = ExecutionDay::Weekday(Weekday::Friday);
        let json = serde_json::to_string(&day).unwrap();
        assert_eq!(json, r#"{"Weekday":5}"#);
        assert_eq!(serde_json::from_str::<ExecutionDay>(&json).unwrap(), day);
        assert!(serde_json::from_str::<ExecutionDay>(r#"{"Weekday":8}"#).is_err());
    }

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    fn monthly(first: &str, n: u8, day: ExecutionDay, last: Option<&str>) -> Schedule {
        Schedule {
            first: d(first),
            last: last.map(d),
            every: Interval::Months(n),
            day,
        }
    }

    #[test]
    fn next_monthly_execution() {
        let s = monthly("2026-01-15", 1, ExecutionDay::Day(15), None);
        assert_eq!(s.next_on_or_after(d("2025-06-01")), Some(d("2026-01-15")));
        assert_eq!(s.next_on_or_after(d("2026-11-15")), Some(d("2026-11-15")));
        assert_eq!(s.next_on_or_after(d("2026-11-16")), Some(d("2026-12-15")));
        assert_eq!(s.next_on_or_after(d("2026-12-20")), Some(d("2027-01-15")));
        // Quarterly from February: Feb, May, Aug, Nov.
        let q = monthly("2026-02-01", 3, ExecutionDay::Day(1), None);
        assert_eq!(q.next_on_or_after(d("2026-11-28")), Some(d("2027-02-01")));
        assert_eq!(q.next_on_or_after(d("2026-06-10")), Some(d("2026-08-01")));
        // A first date after the day: that month's day is skipped.
        let late = monthly("2026-03-20", 1, ExecutionDay::Day(5), None);
        assert_eq!(
            late.next_on_or_after(d("2026-03-01")),
            Some(d("2026-04-05"))
        );
    }

    #[test]
    fn next_execution_at_the_month_end() {
        let s = monthly("2026-01-30", 1, ExecutionDay::Day(30), None);
        assert_eq!(s.next_on_or_after(d("2027-02-01")), Some(d("2027-02-28")));
        assert_eq!(s.next_on_or_after(d("2028-02-01")), Some(d("2028-02-29")));
        let u = monthly("2026-01-31", 1, ExecutionDay::Ultimo, None);
        assert_eq!(u.next_on_or_after(d("2026-04-01")), Some(d("2026-04-30")));
        let m2 = monthly("2026-01-29", 1, ExecutionDay::UltimoMinus(2), None);
        assert_eq!(m2.next_on_or_after(d("2026-02-01")), Some(d("2026-02-26")));
    }

    #[test]
    fn next_execution_ends_with_last() {
        let s = monthly("2026-01-15", 1, ExecutionDay::Day(15), Some("2026-12-15"));
        assert_eq!(s.next_on_or_after(d("2026-12-15")), Some(d("2026-12-15")));
        assert_eq!(s.next_on_or_after(d("2026-12-16")), None);
        // A weekday on a monthly order is no schedule.
        let w = monthly(
            "2026-01-15",
            1,
            ExecutionDay::Weekday(Weekday::Friday),
            None,
        );
        assert_eq!(w.next_on_or_after(d("2026-01-01")), None);
    }

    #[test]
    fn next_weekly_execution() {
        // 2026-11-02 is a Monday; every two weeks on Friday from 2026-11-06.
        let s = Schedule {
            first: d("2026-11-02"),
            last: None,
            every: Interval::Weeks(2),
            day: ExecutionDay::Weekday(Weekday::Friday),
        };
        assert_eq!(s.next_on_or_after(d("2026-10-01")), Some(d("2026-11-06")));
        assert_eq!(s.next_on_or_after(d("2026-11-06")), Some(d("2026-11-06")));
        assert_eq!(s.next_on_or_after(d("2026-11-07")), Some(d("2026-11-20")));
        assert_eq!(s.next_on_or_after(d("2026-11-28")), Some(d("2026-12-04")));
        let weekly = Schedule {
            every: Interval::Weeks(1),
            day: ExecutionDay::Weekday(Weekday::Monday),
            ..s
        };
        assert_eq!(
            weekly.next_on_or_after(d("2026-11-03")),
            Some(d("2026-11-09"))
        );
    }
}
