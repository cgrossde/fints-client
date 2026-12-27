# Standing orders and scheduled transfers: design

Built: listing (HKCDB, HKCSB, steps 1–5), changing and deleting scheduled transfers (HKCSA, HKCSL, step 6) and standing orders (HKCDN, HKCDL, step 7), creating both (HKCSE, HKCDE, section 4.6), with the live tooling for them (step 8 and section 9; the create runs 6 and 7 are still to be run). This design builds on [payments-design.md](payments-design.md) (the pain.001 builder, the payee check, `PaymentJob`, `PaymentOutcomeUnknown`), [jobs-step-design.md](jobs-step-design.md) (`Step<T>`, touchdown paging inside the job, read-job TAN confirmation), [bpd-upd-design.md](bpd-upd-design.md) (`JobDetail`, accessors) and [version-negotiation-design.md](version-negotiation-design.md) (`Order`, `order_version`).

**Sources.** "Messages" is `FinTS_3.0_Messages_Geschaeftsvorfaelle_2022-04-15`: C.10.2.2 (scheduled SEPA transfers: C.10.2.2.1 HKCSE, C.10.2.2.2 HKCSA, C.10.2.2.3 HKCSB v1 and v2, C.10.2.2.4 HKCSL), C.10.2.3 (SEPA standing orders: C.10.2.3.1 HKCDE, C.10.2.3.2 HKCDN, C.10.2.3.4 HKCDB, C.10.2.3.6 HKCDL), D (data dictionary: "Dauerauftragdetails" v3, "Aussetzung" v3, "Parameter SEPA-Dauerauftrag ändern/löschen/einrichten/-bestand", "Parameter terminierte SEPA-Überweisung ändern/einreichen", "Parameter Bestand terminierter SEPA-Überweisungen" v1/v2, "Parameter Löschung terminierter SEPA-Überweisungen", "Ausführungstag", "Ausführungstage pro Monat/Woche", "Turnus", "Turnus in Monaten/Wochen", "Minimale Vorlaufzeit", "Erstmals/Letztmals ausführen am", "Auftrag änderbar/löschbar"). "VoP" is `FinTS_3.0_Messages_Geschaeftsvorfaelle_VOP_1.02_2026_10_19`, C.10.7.1.1 (HIVPPS lists the orders that need the payee check).

## 1. What the banks announce

From the BPD and UPD of the recorded traces (`testbank/fixtures/replay/dkb-12030000.trace.json`, `comdirect-20041155.trace.json`). Lead times are calendar days. HIPINS: `J` = HKTAN required.

| | DKB 12030000 | comdirect 20041155 | Consorsbank 76030080 |
|---|---|---|---|
| HICDBS (list standing orders) | v1 (count input `N`); v2 (`N`, formats `pain.001.001.09`) | v1 (`N`) | none |
| HICDNS v1 (change standing order) | scheduled changes 0, lead 0–30; payee IBAN/BIC `N`, payee name `N`, amount, purpose, first date, unit, interval, day, last date `J`; months `0102030612`, days 01–30, no weekly | scheduled changes 0, lead 1–365; all nine fields `J`; months `0102030612`, days 01–30, weekly every 1 week, Monday–Friday | none |
| HICDLS (delete standing order) | v1 and v2: lead 1–30, scheduled delete `N`, order data required `N` | v1: lead 1–1, scheduled delete `N`, order data required `N` | none |
| HICDES v1 (create standing order) | lead 1–30, months `0102030612`, days 01–30 | lead 1–365, as HICDNS | none |
| HICDUS (suspend) | none | v1 | none |
| HICSBS v1 (list scheduled transfers) | count input `N`, period `N` | `N`, `N` | none |
| HICSAS v1 (change scheduled transfer) | lead 1–360 | lead 1–365 | none |
| HICSLS v1 (delete scheduled transfer) | order data required `N` | order data required **`J`** | none |
| HICSES v1 (create scheduled transfer) | lead 1–360 | lead 1–365 | none |
| pain.001 (HISPAS) | 001.001.03, 001.001.09 | 001.003.03 only (plain and `.xsd`) | (n/a) |
| HIVPPS: payee check required for | HKCDE, HKCDN, HKCSE, HKCSA (with HKCCS, HKIPZ, ...) | HKCDE, HKCDN, HKCSE, HKCSA (with HKCCS, HKIPZ, ...) | (no HIVPPS) |
| HIPINS HKCDB / HKCSB | J / J | **N / N** | (n/a) |
| HIPINS HKCDN, HKCDL, HKCSA, HKCSL | J | J | (n/a) |
| UPD lists the orders for the checking accounts | yes (HKCDB, HKCDE, HKCDL, HKCDN, HKCSA, HKCSB, HKCSE, HKCSL) | **no** (the UPD account lists HKCCS, HKIPZ, HKIPS, but none of these) | (n/a) |

Consequences:

- Version 1 of every segment is enough: both banks offer it. HKCDB v2 and HKCDL v2 (DKB) are not in the 2022 specification (by outside reports they add an execution time to "Dauerauftragdetails"); they are not declared, and `order_version` picks v1.
- The pain.001 versions are the two the builder already writes: 001.001.09 (DKB) and 001.003.03 (comdirect). A reader for exactly these two is new (section 5).
- **Changes need the payee check.** Both banks list HKCDN and HKCSA in HIVPPS, so a change runs the transfer's VoP flow (payments-design §3) with HKCDN or HKCSA as the order. Deletes are not listed and go without it.
- comdirect's UPD does not list the orders. By the rule of jobs-step-design §3 the UPD is reported and the order sent anyway; whether comdirect answers it or rejects it is the first thing the live run shows (section 9).
- DKB wants a TAN to list. A list job pauses like any read; the app should list on demand, not on every refresh.
- HIBSES (DKB) is the scheduled SEPA business direct debit (Messages: "Terminierte SEPA-Firmeneinzellastschrift"), not part of this design.

## 2. Public API

```rust
// jobs
pub async fn standing_orders(dialog: &mut Dialog, account: &Account) -> Result<Step<Listing<StandingOrder>>>;
pub async fn scheduled_transfers(dialog: &mut Dialog, account: &Account) -> Result<Step<Listing<ScheduledTransfer>>>;

pub async fn change_standing_order(dialog: &mut Dialog, edit: &StandingOrderEdit) -> Result<Step<OrderChanged>>;
pub async fn delete_standing_order(dialog: &mut Dialog, order: &StandingOrder) -> Result<Step<OrderDeleted>>;
pub async fn change_scheduled_transfer(dialog: &mut Dialog, edit: &ScheduledTransferEdit) -> Result<Step<OrderChanged>>;
pub async fn delete_scheduled_transfer(dialog: &mut Dialog, order: &ScheduledTransfer) -> Result<Step<OrderDeleted>>;

pub struct Listing<T> {
    pub orders: Vec<T>,
    pub unreadable: Vec<RawSegment>,     // an HICDB/HICSB whose pain.001 or details did not parse (raw fallback)
}

pub struct Payment {                     // the one credit transfer inside the order's pain.001
    pub payee_name: String,
    pub payee_iban: Iban,
    pub payee_bic: Option<Bic>,
    pub amount: Decimal,                 // EUR
    pub purpose: String,                 // RmtInf/Ustrd, may be empty
    pub end_to_end_id: Option<String>,   // None for NOTPROVIDED
}

pub struct StandingOrder {
    pub account: Account,
    pub order_id: Option<String>,        // "Auftragsidentifikation"; None: the bank gave none (no change, see 4.4)
    pub payment: Payment,
    pub schedule: Schedule,
    pub next_execution: Option<NextExecution>,
    pub suspended: bool,                 // HICDB "Aussetzung" present; the listing shows the order as it runs next
    pub changeable: Option<bool>,        // HICDB "Auftrag änderbar"; None: not sent
    pub deletable: Option<bool>,         // HICDB "Auftrag löschbar"
    source: OrderSource,                 // private, serialised: the descriptor as listed and the debtor name (4.1)
}
pub struct Schedule {
    pub first: Date,                     // "Erstmals ausführen am"
    pub last: Option<Date>,              // "Letztmals ausführen am"
    pub every: Interval,
    pub day: ExecutionDay,
}
pub enum Interval { Months(u8) /* 1..=12 */, Weeks(u8) /* 1..=52 */ }
pub enum ExecutionDay {
    Day(u8),                             // 1..=30 of the month
    Ultimo,                              // 99, also the 31st; offered only where the BPD lists 99 (neither bank does)
    UltimoMinus(u8),                     // 98 → 1, 97 → 2
    Weekday(jiff::civil::Weekday),       // weekly: 1 = Monday .. 7 = Sunday
}
pub struct NextExecution { pub date: Date, pub computed: bool }  // computed: by Schedule::next_on_or_after, not sent by the bank

pub struct ScheduledTransfer {
    pub account: Account,
    pub order_id: Option<String>,
    pub payment: Payment,
    pub execution_date: Date,            // pain.001 ReqdExctnDt
    pub changeable: Option<bool>,        // HICSB v1 "Auftrag änderbar"
    pub deletable: Option<bool>,         // HICSB v1 "Auftrag löschbar"
    source: OrderSource,
}

pub struct StandingOrderEdit { /* from StandingOrder::edit(); public fields: */
    pub payment: PaymentEdit,            // payee_name, payee_iban, payee_bic, amount, purpose
    pub schedule: Schedule,
    /* private: the listed order (account, order ID, source, flags) */
}
pub struct ScheduledTransferEdit { pub payment: PaymentEdit, pub execution_date: Date, /* private: the listed order */ }

pub struct OrderChanged {
    pub order_id: String,                // HICDN/HICSA "Auftragsidentifikation" (the new one when the bank assigned one)
    pub previous_order_id: Option<String>, // "Auftragsidentifikation alt"
    pub status: OrderStatus,             // Accepted (0010) | Executed (0020)
    pub payee_check: Option<VopResult>,
}
pub struct OrderDeleted {
    pub order_id: String,                // the order ID sent
    pub status: OrderStatus,             // 0010 "zur Löschung vorgemerkt" | 0020 "gelöscht"
}
```

- **An edit starts from a listed order.** `StandingOrder::edit(&self) -> StandingOrderEdit` copies every field; the caller changes some and passes the whole edit. That matches Messages C.10.2.3.2 and C.10.2.2.2 ("die Felder sind so zu belegen, wie ... nach der Änderung ausgeführt werden soll, d.h. es sind nicht nur die zu ändernden Felder zu belegen"), and it keeps the order ID, account and the listed pain.001 version with the edit, so the caller cannot pair them wrongly.
- **Validation before contact.** `StandingOrderEdit::check(&rules, today) -> Result<(), InvalidTransfer>` and the same for `ScheduledTransferEdit`; the job runs it too. It applies the transfer rules of payments-design §2 (charset, lengths, amount) to the fields of `payment` the caller changed; a field left as listed is the bank's and goes out unchecked, because web banking and older channels store orders those rules would refuse, and such an order must stay changeable in its other fields and deletable. IBAN and BIC are parsed either way. Then the rules of section 3: a changed field the bank does not let change, a changed interval or day not in the BPD (a listed one the BPD no longer offers does not block an amount-only change), a changed first date outside the lead time, a first date that is not an execution day of the schedule (Messages D "Erstmals ausführen am": checked when the edit changes the first date, interval or day, since a listed first date may be the bank's next execution moved to a business day), `last` before `first` or in the past, no order ID, a structured purpose (below). A delete checks only the order ID, the deletable flag and that the bank offers it; with order data the listed values go out as listed. `InvalidTransfer` gains the fields (`Schedule`, `FirstExecution`, `LastExecution`, `ExecutionDate`, `OrderId`) and reasons (`NotChangeable`, `NotOffered`, `OutsideLeadTime`, `OffSchedule`); `Category::InvalidInput` as before. Nothing is sent on an error. Built: the fields `ExecutionDate`, `OrderId`, `Schedule` (unit, interval, day), `FirstExecution` and `LastExecution`; the reasons `NotChangeable` (the order, or the field, may not change), `NotOffered` (the job, or an interval or day not in HICDNS), `OutsideLeadTime`, `OffSchedule` (a weekday for a monthly order or the reverse, a first date off the schedule, a last date before the first or in the past), `StructuredPurpose` (the listed purpose is a creditor reference in `Strd`: the builder writes `Ustrd` only, so neither a change nor a delete with the order data is sent) and `Missing` (no order ID); `ScheduledTransfer::check_delete` and `StandingOrder::check_delete` for a delete. A last date is not held to being an exact execution day: the spec asks for one, but no other client enforces it and a bank's business-day shift would make a strict check wrong, so the bank decides.
- **TAN and payee check** come as for a transfer: `Step::NeedTan`, `NeedVopConfirmation`, `VopPending`, answered with `submit_tan`, `poll`, `confirm_vop`, `cancel`. No new step variant.
- **Values are serialisable** (`Serialize`, `Deserialize`): the app stores a listing and edits from it in a later dialog. `StandingOrder` and `ScheduledTransfer` hold payee data and are as sensitive as a `PausedDialog`.
- **Freshness is the caller's.** Messages C.10.2.3 and C.10.2.2.2 say the client must fetch the current list before a change, so changes made elsewhere are not overwritten. The change jobs do not list first by themselves: at DKB that would cost a second TAN. The rustdoc says: list in the same session, right before the user edits. A bank that sees a stale order answers 9010/9210 (section 7).

## 3. Rules the app reads

The BPD values are bank-wide, so they join `Capabilities` once, not per account:

```rust
pub struct Capabilities {
    pub accounts: Vec<AccountCapabilities>,
    pub standing_orders: Option<StandingOrderRules>,       // None without HICDBS
    pub scheduled_transfers: Option<ScheduledTransferRules>, // None without HICSBS and HICSES
}
pub struct StandingOrderRules {
    pub create: Option<StandingOrderCreateRules>,          // HICDES; None: not offered. As the change rules without `fields`
    pub change: Option<StandingOrderChangeRules>,          // HICDNS; None: not offered
    pub delete: Option<DeleteRules>,                       // HICDLS
}
pub struct StandingOrderChangeRules {
    pub fields: ChangeableFields,                          // the nine "... änderbar" flags
    pub lead_days: LeadDays,                               // min ..= max
    pub months: Vec<u8>,                                   // "Turnus in Monaten"; 00 expanded to 1..=12
    pub month_days: Vec<ExecutionDay>,                     // "Ausführungstage pro Monat"; 00 expanded
    pub weeks: Vec<u8>,                                    // "Turnus in Wochen"; empty: no weekly orders
    pub week_days: Vec<Weekday>,                           // "Ausführungstage pro Woche"; 0 expanded to all
}
pub struct ChangeableFields {
    pub payee_account: bool, pub payee_name: bool, pub amount: bool, pub purpose: bool,
    pub first_execution: bool, pub unit: bool, pub interval: bool, pub day: bool, pub last_execution: bool,
}
pub struct DeleteRules { pub lead_days: Option<LeadDays> }  // HICDLS has one; HICSLS none
pub struct ScheduledTransferRules {
    pub create: Option<LeadDays>,                          // HICSES
    pub change: Option<LeadDays>,                          // HICSAS
    pub delete: bool,                                      // HICSLS offered
}
pub struct LeadDays { pub min: u16, pub max: u16 }
```

- **What the UI may change.** `StandingOrder::editable(&rules) -> ChangeableFields`: the bank's flags, all false when the order says `changeable: Some(false)` (Messages D "Auftrag änderbar": special kinds of standing orders may be deleted but not changed) or has no order ID. At DKB that is amount, purpose and the schedule, never the payee; at comdirect everything. The app disables the rest.
- **Not exposed.** "Anzahl terminierter Änderungen" is 0 at both banks: a change applies from the next execution, and HKCDN field 5 (execution date of the change) is never sent. Scheduled deletes (`N` at both) are not offered either. Suspensions (HKCDU, comdirect only) are out of scope. A bank with scheduled changes still works; it just gets immediate ones.
- **Lead time.** For a standing order, "Minimale Vorlaufzeit" is how long before its next execution an order must be in (Messages D). `check` enforces it on a new or changed `first` date only (Messages D ties the lead time to "Erstmals ausführen am"; `last` must only be a future execution date on the schedule): with DKB's 0–30 days a `last` in two years is the bank's to accept. For a scheduled transfer, the new `execution_date` must lie in today + min ..= today + max (HICSAS). Whether a change to the amount alone, inside the lead time before the next execution, is rejected or applied from the execution after is not specified; `check` lets it through, and the bank's answer decides (section 9).
- **Job kinds.** `JobKind` gains `StandingOrders`, `ChangeStandingOrder`, `DeleteStandingOrder`, `ScheduledTransfers`, `ChangeScheduledTransfer`, `DeleteScheduledTransfer`; each per account with `support`, `upd` and `tan_required` as today.

## 4. Flow

### 4.1 Listing (HKCDB 1, HKCSB 1)

- **Request.** KTI of the account, "Unterstützte SEPA pain messages" = the descriptors of HISPAS (HICSBS v2 formats when the bank sends v2 and we ever declare it) that the reader understands, in the bank's spelling, 001.001.09 first. None in common: `VersionMismatch` with code `pain.001`, nothing sent. No order ID (all orders), no period (HICSBS "Zeitraum möglich" `N` at both), no maximum count (`N` at both).
- **Answer.** One HICDB/HICSB per order. Each is read into a value: the pain.001 (section 5) gives `Payment` and, for a scheduled transfer, `execution_date`; HICDB field 5 "Dauerauftragdetails" gives `Schedule`. A segment that does not parse goes to `Listing::unreadable` with its error and a log line; the other orders are still returned (AGENTS.md "Raw fallback"). 3010 is an empty list. Outside reports say some banks answer an empty list with 3290 or 0020 alone; the code list defines 3290 as "Bankleitzahl/BIC ungültig", so it is not read as empty. On the first answer it does not matter (any answer without data is complete). After a TAN, an answer without data and without 3010 sends the order once more (jobs-step-design §2, "Confirmation"); a second such answer is an empty listing, so a bank of that kind costs one extra message, not a TAN loop.
- **Descriptor kept.** Each value keeps the descriptor it came with and the pain's debtor name (`OrderSource`): Messages C.10.2.3.2, C.10.2.2.2 and C.10.2.2.4 require the change and delete messages to use "das gleiche pain message-Schema ..., welches zuvor in der Bestandsabfrage durch das Kreditinstitut geliefert wurde".
- **Touchdown and TAN.** The existing read-job machinery: `JobInput::StandingOrders { account, descriptors, touchdown, found }` (and `ScheduledTransfers`), pages until no 3040, a TAN on any page pauses with the pages so far, a TAN answer without HICDB/HICSB and without 3010 sends the page again (jobs-step-design §2, "Confirmation"). `AnyResume::{StandingOrders, ScheduledTransfers}`.
- **3041 (national orders).** Messages says that after 3041 the client must list the corresponding non-SEPA orders (HKDAB/HKTUB). No recorded bank announces those (no HIDABS, HITUBS), and national standing orders ended with the SEPA migration. The job ignores the request: 3041 stays a notice in `Completed::notices`, and a `log::warn` names it. 3042/3043 are notices.

### 4.2 Next execution date

HICDB has no field for it. The spec says the order is shown "so, wie er zum nächsten Termin ausgeführt würde", and outside reports say banks put the next date into the pain.001 `ReqdExctnDt` (some as `<DtTm>`, with a time zone, instead of `<Dt>`). DKB does not: it sends `ReqdExctnDt` as `<Dt>` without a future date and puts the next execution into the first-date element of the Dauerauftragsdetails, so the computed date equals that first date (live 2026-11-29, section 11). The rule stays as it is and covers both:

- A `ReqdExctnDt` (`Dt`, or the calendar day of `DtTm`) that is not 1999-01-01 and not before today is taken as the bank's next date: `computed: false`. It is not checked against the schedule: the bank may have moved it to a business day.
- Otherwise `Schedule::next_on_or_after(today) -> Option<Date>` computes it: `computed: true`. `None` when `last` has passed.
- `next_on_or_after` is public and pure. Monthly: `first` plus k × n months, on `day`; `Day(d)` past the month's end (30 in February) falls on the last day; `Ultimo` is the last day, `UltimoMinus(k)` k days before it. Weekly: `first` plus k × 7n days. The date is the nominal one: it does not move to the next business day, because the library has no bank calendar (3030 tells the client of a shift when an order is sent). The rustdoc says so, so the app shows it as "around".

### 4.3 Change (HKCDN 1, HKCSA 1)

The change is a payment order with the transfer's flow (payments-design §3): message 1 is `HKVPP + HKCDN + HKTAN:4` when HIVPPS lists HKCDN, else `HKCDN + HKTAN:4`; then HKVPA, polling, confirmation, TAN, exactly as for HKCCS. The difference is the order segment.

- **HKCDN 1:** KTI (the listed account), the listed descriptor, a pain.001 built from the edit, no execution date (no scheduled changes, section 3), the order ID, "Dauerauftragdetails" from `schedule` (mandatory while "Anzahl terminierter Änderungen" ≤ 1).
- **HKCSA 1:** KTI, the listed descriptor, a pain.001 built from the edit with `ReqdExctnDt` = `execution_date`, the order ID (mandatory).
- **The pain.001** is built fresh by the existing builder from the edit, with new `MsgId` and `PmtInfId` and the listed `EndToEndId` (a new one when it was NOTPROVIDED), in the listed version; a listed version it cannot write is `VersionMismatch` before sending. Outside reports agree that clients build a new pain.001 rather than resending the bank's, and that no bank was seen rejecting it. `ReqdExctnDt` is the new date for HKCSA and 1999-01-01 for HKCDN (the schedule travels in "Dauerauftragdetails"; the spec sets no date for it, open question 1).
- **Generalising `PaymentJob`.** `PaymentKind` gains `ScheduledChange { order_id }`, `ScheduledDelete { order_id, send_data }`, `StandingChange { order_id, details }` and `StandingDelete { order_id, send_data, details }`; `details` is the "Dauerauftragdetails" as plain data (the first date as the bank sent it while unchanged, so a 31st the month lacks goes back as listed). The VoP state, the verbatim pain bytes for HKVPA, the outcome-unknown marker and freeze/thaw are shared. A paused change or delete is `AnyResume::OrderChange(Resume<OrderChanged>)` or `AnyResume::OrderDelete(Resume<OrderDeleted>)`, one per value type, for both kinds of order. The jobs are `jobs::change_scheduled_transfer`, `jobs::delete_scheduled_transfer`, `jobs::change_standing_order` and `jobs::delete_standing_order`. HICDN is read as HICSA is.
- **Answer.** HICDN/HICSA carry the order ID (new, and the old one). An answer without them but with 0010/0020 is still `Done`, with the order ID as sent. **Never resent**, as a transfer: after the order went out, an error that is not a class 9 rejection is `PaymentOutcomeUnknown` (with the pain IDs); the caller lists again to see what the bank holds.

### 4.4 Delete (HKCDL 1, HKCSL 1)

`HKCDL + HKTAN:4` / `HKCSL + HKTAN:4`. Not in HIVPPS at either bank (nor in any captured HIVPPS), so no payee check. A delete with the order data, at a bank that lists it there, runs the transfer flow as a change does; a delete without order data never sends HKVPP, as no payee goes out.

- **HKCDL 1:** KTI, the order ID, the listed "Dauerauftragdetails" (mandatory), no execution date (no scheduled deletes). Descriptor and pain.001 only when HICDLS "Senden der Auftragsdaten erforderlich" is `J` (neither bank): then built as in 4.3 from the listed values, in the listed version.
- **HKCSL 1:** KTI, the order ID; descriptor and pain.001 (built from the listed values, listed version, listed date) only when HICSLS says `J` (comdirect).
- Without an order ID, HKCDL would still be possible from the order data (Messages C.10.2.3.6); the library deletes by ID only, so both jobs refuse an order without one (`InvalidTransfer { field: OrderId, reason: Missing }`). HKCSL needs the ID anyway.
- **Answer.** No data segment (Messages: "Es werden keine Datensegmente zurückgemeldet"). The job ends with the answer that carries the order's 0010/0020; it is **never resent**, so the read-job rule "no data segment → send again" must not apply to it (`JobInput::order()` is `None`, as for a transfer). After the order went out, an error that is not class 9 is `FinTSError::OrderOutcomeUnknown { order: SegmentType, order_id: String }` (`Category::OutcomeUnknown`); the caller lists again. (A new variant, because a delete has no pain IDs; `PaymentOutcomeUnknown` stays for orders that carry a pain.001, a change among them.) A cancel at the delete's TAN is `Cancelled::DeleteSubmitted { order_id }`: the bank holds the delete and may still carry it out.

### 4.5 Delete and resubmit

Messages C.10.2.2.2 and C.10.2.3.2 allow a change by deleting the order and submitting it again when the bank offers no change, or when a field is not changeable. **Not built.** Both banks offer HKCSA and HKCDN, so the fallback would serve no recorded bank. It costs two TANs and two payee checks, and it is not atomic: if the resubmit fails, the order is gone. When HKCDE/HKCSE exist (section 4.6) the app can compose it, with the user told that it happens in two steps; that is a product decision, not a library one. The one place it would matter soon is DKB, where the payee of a standing order cannot be changed.

### 4.6 Creating (HKCSE 1, HKCDE 1)

`jobs::create_scheduled_transfer(dialog, &NewScheduledTransfer)` and `jobs::create_standing_order(dialog, &NewStandingOrder)`, both `-> Result<Step<OrderCreated>>`. Both ran at DKB on 2026-12-27 ([banks/dkb.md](banks/dkb.md)).

```rust
pub struct NewScheduledTransfer { pub transfer: Transfer, pub execution_date: Date }
impl NewScheduledTransfer {
    pub fn check(&self, rules: &ScheduledTransferRules, today: Date, upd_holder: Option<&str>)
        -> Result<CheckedTransfer, InvalidTransfer>;
}
pub struct NewStandingOrder { pub transfer: Transfer, pub schedule: Schedule }
impl NewStandingOrder {
    pub fn check(&self, rules: &StandingOrderRules, today: Date, upd_holder: Option<&str>)
        -> Result<CheckedTransfer, InvalidTransfer>;
}
pub struct OrderCreated {
    pub order_id: Option<String>,        // HICSE / HICDE "Auftragsidentifikation", optional in the spec
    pub end_to_end_id: String,           // as sent: finds the order in a listing
    pub status: OrderStatus,
    pub payee_check: Option<VopResult>,
}
```

- **Check before contact.** A bank without the job is `VersionMismatch` from the job (`NotOffered` from `check`). `Instant::Require` is refused (`Instant: NotOffered`; `Prefer` goes out as a standard transfer), then `Transfer::check`.
  - Scheduled transfer: the date in today + min ..= today + max of `ScheduledTransferRules::create` (`ExecutionDate: OutsideLeadTime`). Business days are the bank's: 3030 is a notice.
  - Standing order, against `StandingOrderRules::create` (HICDES): the day fits the unit (`Schedule: OffSchedule`), interval and day are in the lists (`Schedule: NotOffered`), `first` is an execution day (`FirstExecution: OffSchedule`) within the lead time (`OutsideLeadTime`), `last` is not before `first` (`LastExecution: OffSchedule`). These are the rules `StandingOrderEdit::check` applies to what a change touches. HICDES "Maximale Anzahl Verwendungszweckzeilen" is not checked (Messages D says not to).
- **Segments.** HKCSE is KTI, descriptor, pain.001; `ReqdExctnDt` is the date. HKCDE adds "Dauerauftragdetails" (Messages C.10.2.3.1, mandatory); its pain.001 carries 1999-01-01, as for HKCDN.
- **Order.** `HKVPP + order + HKTAN:4`, then as HKCCS (payments-design §3). The pain.001 version is chosen from HISPAS by `descriptor_for`.
- **Answer.** 0010/0020 ends the job. No HICSE/HICDE, an empty one or an unreadable one gives `order_id: None`: the spec then has the client fetch the listing. Never resent; an unclear outcome is `PaymentOutcomeUnknown`, a cancel at the TAN `Cancelled::OrderSubmitted`.
- **Paused.** `AnyResume::OrderCreate(Resume<OrderCreated>)` for both kinds.

## 5. pain.001

- **Versions.** 001.001.09 and 001.003.03, the builder's two. HKCDB/HKCSB announce only those, so the bank answers in one of them. A listed order in another version (the bank ignored the announcement) goes to `unreadable`.
- **Reader** (`src/formats/pain001.rs`, crate-private `read(descriptor, bytes) -> Result<ListedPain, FinTSError::Pain001>`): by element name inside the version's namespace; exactly one `PmtInf` with one `CdtTrfTxInf` (else an error: a standing order is a single transfer). Read: `Dbtr/Nm` (the debtor name the change pain.001 repeats; the UPD holder when it is empty), `DbtrAcct/Id/IBAN` (compared with the account; a mismatch is logged, not fatal), `ReqdExctnDt` (`<Dt>` in .09, plain in 003.03), `PmtId/EndToEndId` (NOTPROVIDED → `None`), `Amt/InstdAmt` (`Ccy` must be EUR), `CdtrAgt` BIC (`BICFI` / `BIC`), `Cdtr/Nm`, `CdtrAcct/Id/IBAN`, `RmtInf/Ustrd` (several are joined with nothing; a structured `Strd` is kept as its text and marked, so the order is not sent again). `ReqdExctnDt` is read as `Dt` or as the date part of `DtTm`. Bank data is not checked against the SEPA charset: a listed name with characters the builder rejects is shown as is and must be cleaned before a change (`check` says which field).
- **Builder.** `Pain001Input` gains `execution_date: Option<Date>`; `None` keeps `EXECUTION_DATE` (1999-01-01) for HKCCS, HKIPZ and HKCDN; HKCSE, HKCSA and HKCSL send the date. A bank that rejects 1999-01-01 in HKCDN (9150/9210) gets the next execution date through a profile field, not a branch.
- **Tests.** Golden files for the reader in both versions (synthetic, `tests/fixtures/pain/`), including a bank-shaped standing order and a scheduled transfer; build-then-read round trips; the descriptor choice per recorded BPD.

## 6. Codec, BPD, masking

New `#[derive(Segment)]` structs with wire-string tests, the parameter strings taken from the recorded BPD lines above:

| Segment | Fields | Source |
|---|---|---|
| HKCDB 1 | KTI, pain descriptors DEG, order ID `an..99`, max entries `num..4`, touchdown `an..35` | Messages C.10.2.3.4 |
| HICDB 1 | KTI, descriptor, pain `bin`, order ID, Dauerauftragdetails v3, Aussetzung v3, änderbar, aussetzbar, löschbar `jn` | C.10.2.3.4, D |
| HICDBS 1 | common head + count input `jn` | D |
| HKCDE 1 / HICDE 1 / HICDES 1 | KTI, descriptor, pain, details / order ID (optional) / purpose lines, lead min/max, months, month days, weeks, week days | C.10.2.3.1, D |
| HKCDN 1 / HICDN 1 / HICDNS 1 | KTI, descriptor, pain, execution date, order ID, details / order ID, old order ID / scheduled changes, lead min/max, nine `jn`, months `dig..24`, month days `dig..64`, weeks `dig..104`, week days `dig..7` | C.10.2.3.2, D |
| HKCDL 1 / HICDLS 1 | KTI, descriptor, pain, execution date, order ID, details / lead min/max, scheduled `jn`, data required `jn` | C.10.2.3.6, D |
| HKCSB 1 / HICSB 1 / HICSBS 1 | KTI, descriptors, from, to, max entries, touchdown / KTI, descriptor, pain, order ID, löschbar, änderbar / count input, period `jn` | C.10.2.2.3.1, D |
| HKCSE 1 / HICSE 1 / HICSES 1 | KTI, descriptor, pain / order ID (optional) / lead min/max | C.10.2.2.1, D |
| HKCSA 1 / HICSA 1 / HICSAS 1 | KTI, descriptor, pain, order ID / order ID, old order ID / lead min/max | C.10.2.2.2, D |
| HKCSL 1 / HICSLS 1 | KTI, descriptor, pain, order ID / data required `jn` | C.10.2.2.4, D |
| Dauerauftragdetails 3 (DEG) | first `dat`, unit `M`/`W`, interval `num..2`, day `num..2`, last `dat` | D |
| Aussetzung 3 (DEG) | yearly `jn`, from, until, count, amount | D (read only to set `suspended`) |

- **BPD.** `JobDetail::{StandingOrderList, StandingOrderCreate, StandingOrderChange, StandingOrderDelete, ScheduledList, ScheduledCreate, ScheduledChange, ScheduledDelete}`; accessors `Bpd::standing_order_rules()`, `Bpd::scheduled_transfer_rules()` build the section 3 types. `Order` gains `StandingOrders`, `CreateStanding`, `ChangeStandingOrder`, `DeleteStandingOrder`, `ScheduledTransfers`, `CreateScheduledTransfer`, `ChangeScheduledTransfer`, `DeleteScheduledTransfer`. HICDUS stays header-only.
- **Masking** (`src/mask.rs`, `src/mask/shape.rs`) before any live run, or the recorder asks about unknown segments: KTI in field 1 of every new segment; order IDs pseudonymised (`ORDER`, as for HIIPZ); the pain.001 field shaped as `Format::Pain` (HICDB/HICSB/HKCDE/HKCDN/HKCSE/HKCSA/HKCDL/HKCSL field 3); the dates of Dauerauftragdetails as `DATE`; the Aussetzung amount masked; HKCSB from/to as `DATE`. Tests in `src/mask/tests.rs` as for HKCCS.

## 7. Return codes

From Messages (examples per segment), mapped to existing `Kind`s where possible: 3010 (empty list, notice), 3040 (touchdown), 3041/3042/3043 (notices, 4.1), 3030 "kein Bankgeschäftstag, ausgeführt am ..." (notice; the app shows it), 9010 "zur Zeit nicht änderbar / bereits zur Löschung vorgemerkt / inkonsistent / Auftragsidentifikation stimmt nicht mit Auftragsdaten überein" (`Rejected`), 9160 "Auftragsidentifikation fehlt" (`ClientFault`: a builder bug), 9210 "Auftrag existiert nicht", "Datum liegt nicht in der Zukunft / zu weit in der Zukunft", "kein Ausführungsdatum", "IBAN des Auftraggebers darf nicht geändert werden", "Turnus ist kein Ausführungsturnus" (`Rejected`, text shown, as for transfers). The rustdoc of the change and delete jobs tells the caller to list again after a 9010 or 9210 that names the order.

## 8. Test bank

`BankModel::standing: Option<StandingModel>` (`testbank/src/model.rs`, engine in `testbank/src/engine/standing.rs`): a store of synthetic standing orders and scheduled transfers per account (synthetic names, IBANs, amounts), each with an order ID (`DA<nnnn>`, `TU<nnnn>`; one without), the flags, and a pain.001 version per profile. BPD parameters from the profile (section 1 values for `dkb()` and `comdirect()`; `consorsbank()` has none). Switches: `page_size` (touchdown), `reqd_exctn_dt: Next | First | Placeholder` (open question 1), `new_order_id_on_change`, `answer_3041`, `list_only_some` (orders hidden from the list, for banks that list only FinTS-made orders), `reject_stale` (9010 when the order changed at the bank since it was listed).

- HKCDB/HKCSB: checks the descriptors (announced version must be in the BPD), pages, TAN by HIPINS (DKB `J`, comdirect `N`), 3010 when empty.
- HKCDN/HKCSA: through `engine/payments.rs` (VoP when listed, same strict message shapes); checks order ID known (9210), changed fields allowed by HICDNS (9210/9010), interval and day in the BPD (9210), lead times (9210), the listed descriptor (else violation), `ReqdExctnDt` rule; applies the change and gives a new order ID with the switch. Built for HKCDN: the nine HICDNS flags are read from the profile's raw parameter (a changed field it does not allow is 9210 "Wert nicht änderbar"), a changed interval or day outside its lists 9210 "Turnus ist kein Ausführungsturnus"; the change (payment and details) is recorded and applied to later HKCDB listings.
- HKCSE, HKCDE: through `engine/payments.rs` as HKCCS, a descriptor from HISPAS; HKCSE is 9210 without a real `ReqdExctnDt`, HKCDE 9150 with one (its schedule is not checked against HICDES); recorded with the payments and listed by later HKCSB or HKCDB. `no_order_id_on_create` leaves HICSE or HICDE empty, `created_listed_later` lists the order only from the next dialog on.
- HKCDL/HKCSL: order ID known (9210), data present when required and matching the stored order (else 9010); removes the order. Built for HKCSA and HKCSL: changes and deletes are recorded with the payments (`BankHandle::payments()`, `order` `HKCSA`/`HKCSL`) and applied to later HKCSB listings; an unknown order ID is 9210, HKCSA without a real `ReqdExctnDt` 9210, HKCSL order data that does not match the stored order 9010; `new_order_id_on_change` gives `<old>-1` and names both IDs in HICSA. The test bank has no clock, so it checks no lead time (the library does). HKCDL likewise: an unknown order ID is 9210, details or order data (when HICDLS asks for it) that do not match the stored order 9010. `list_only_some` and `reject_stale` are not built.

Tests (`tests/standing_orders_test.rs`): list at both profiles (comdirect without TAN, DKB with a decoupled TAN, freeze/thaw at the TAN), paging with a TAN on page 2, 3010, an unreadable order next to good ones, 3041 as a notice; next-date computation (unit tests over months, weeks, ultimo, February, `last` passed); change amount at DKB (payee field refused before sending), change everything at comdirect, close match on a changed payee → `NeedVopConfirmation`, change with a new order ID, stale order 9010; delete both kinds, delete with data required (comdirect HKCSL), cut wire after the delete → `OrderOutcomeUnknown` and at most one deletion; capabilities and rules from both recorded BPDs.

## 9. Live runs

A human runs them ([plan.md](plan.md), "Live runs"). Each needs the masking of section 6 first. Results go into `docs/banks/comdirect.md`, `docs/banks/dkb.md` and [across-banks.md](banks/across-banks.md).

New: `examples/standing_orders.rs` (feature `trace`), run through `scripts/try-bank.sh <BLZ> --standing-orders`: logs in, lists standing orders and scheduled transfers of every account whose UPD or BPD says they may be listed (and, at comdirect, the checking account in spite of its UPD), prints them on the terminal (payee name, IBAN, amount, schedule, next date and whether it was computed), and writes `testbank/fixtures/replay/local/<bank>-<BLZ>.standing.trace.json`. It sends no change. `--standing-orders --change` and `--standing-orders --delete` (built) log in, ask for one account, list its orders in the same dialog and ask for one by number (`S1`, `T1`). A change asks for amount, purpose and date (the first execution of a standing order, the execution date of a scheduled transfer), only where the bank allows it; Enter keeps the listed value, above 2.00 needs `FINTS_ALLOW_AMOUNT`. The edit is checked, shown, and sent only after `[y/N]`; the payee check and TAN run through the transfer example's loop (`examples/common/drive.rs`). The account is listed again, and the facts block gives, without personal data: the fields changed, how many days from today the first date sent lies and whether it went as listed, the answer (status, new order ID, payee check outcome, codes), and after the change whether amount, purpose, unit/interval/day, last and first date are as sent; after a delete whether the order is still listed. The traces are `<bank>-<BLZ>-<time>.standing-change.trace.json` / `.standing-delete.trace.json`, one per run, not replayed. `--dry-run --standing-orders --change` (or `--delete`) rehearses it against the test bank.

Order of runs, from the repository root:

1. **comdirect listing** (no TAN): `scripts/try-bank.sh 20041155 --standing-orders`. Before it, set up in comdirect's web banking one standing order and one scheduled transfer to your own account at another bank, 1.00 EUR, starting at least a month ahead.
2. **DKB listing** (TAN): the same setup in DKB's web banking, then `scripts/try-bank.sh 12030000 --standing-orders`.
Runs 3 to 5 are at DKB: comdirect refuses the listing on its clearing account (9380), so no comdirect order can be changed through FinTS. Before them, set up in DKB's web banking a 1.00 EUR standing order and a 1.00 EUR scheduled transfer to your own account at another bank, **at least a day before** the runs (a new order may only be changed from the next day, code list 9210).

3. **Change the scheduled transfer**, amount 1.00 → 1.01: `scripts/try-bank.sh 12030000 --standing-orders --change`, then list again.
4. **Change the standing order**, amount only, the same way; list again and compare the schedule (open question 10). Pick an order whose next execution is more than a day away (open question 11).
5. **Delete** both test orders with `--delete`, then list again to see them gone.

Runs 3 to 5 ran on 2026-12-01: all four orders went through, and the results are in section 11 and [banks/dkb.md](banks/dkb.md). Run 3's trace was overwritten by run 4's: a run then wrote one fixed name per bank. Its summary was recorded, and runs now name their trace with the time.

**Creating.** `--standing-orders --create` logs in, asks for one account, lists its orders, asks for the kind, payee (name, IBAN, optional BIC), amount (default 1.00, above it only with `FINTS_ALLOW_AMOUNT`), purpose (default "Test") and dates (proposed 14 days ahead, within the bank's lead time; a standing order monthly unless another offered interval is picked, never on the 31st, last execution optional), shows the order and sends it only after `[y/N]`. One run creates exactly one order. It then lists the account again at once in the same dialog, and again each time Enter is pressed (`q` finishes); a failed listing ends the loop and names the plain listing command, with no reconnect. The facts block gives, without personal data: kind, days ahead, interval, whether a last date is set, status, codes, whether an order ID came back, payee check outcome, whether a TAN was needed, and per listing the seconds since creating, whether the order was found (by order ID, else end-to-end ID), whether amount, purpose, date and schedule are as sent and whether the listed order ID is the one returned. The trace is `<bank>-<BLZ>-<time>.standing-create.trace.json`, not replayed. `--dry-run --standing-orders --create` rehearses it. **The order is real and is executed on its date unless deleted**; the run ends with the delete command, also when the outcome is unknown.

Runs 6 and 7 ran on 2026-12-27: both orders were created, listed after about a minute and deleted the same day; the results are in section 11 and [banks/dkb.md](banks/dkb.md). They are at DKB, each command its own run, in this order. The payee is your own account at another bank.

6. **Scheduled transfer:** `scripts/try-bank.sh 12030000 --standing-orders --create` (choose "scheduled transfer"). Keep listing until the order shows. Then `scripts/try-bank.sh 12030000 --standing-orders --delete` and pick that `T` order.
7. **Standing order:** `scripts/try-bank.sh 12030000 --standing-orders --create` (choose "standing order"; the run used every two months with a last date). Then `scripts/try-bank.sh 12030000 --standing-orders --delete` and pick that `S` order.

A bank may refuse to delete an order made the same day (9210, "erst am Folgetag"): then run the delete the next day, well before the order's date.

Each run is then summarised with `cargo run -q --features trace --example trace_summary -- <trace>` and, for listings, replayed by `REPLAY_LOCAL=1 cargo test -q --test replay_test`. A listing trace with the orders masked may become a committed replay fixture after `trace_remask` (adding-a-bank.md, "Making the bank a regression test").

## 10. Steps

Each step ends with `cargo test --workspace` green for its tests, its docs updated (`/update-docs`) and a CHANGELOG entry; the full set of checks of AGENTS.md "Done" runs at the end of the last step.

| # | Step | Ends with | Model |
|---|---|---|---|
| 1 | Codec and BPD: the segments and DEGs of section 6, `JobDetail` variants, `Order` variants, the rule accessors and types of section 3, masking and shaping | wire-string tests from the recorded BPD strings; rule accessors over both trace BPDs; mask tests | Sonnet |
| 2 | pain.001 reader (section 5) and the builder's `execution_date` | golden files for both versions, round trips | Sonnet |
| 3 | Listing: public types of section 2 for reading, `standing_orders` and `scheduled_transfers`, `Schedule::next_on_or_after`, `JobKind`s and `Capabilities` rules, test bank list answers | `tests/standing_orders_test.rs` listing cases; next-date unit tests | **Opus** (sets the public types) |
| 4 | Live tooling for listing: `examples/standing_orders.rs` (list only), `try-bank.sh --standing-orders`, docs/adding-a-bank.md | `scripts/try-bank.sh --dry-run`-style run against the test bank; **stop: the owner runs 9.1 and 9.2** | Sonnet |
| 5 | Record the listing results: bank pages, answer open questions 1–4, adjust 4.2 and the test bank profiles to what was seen | replay of the local traces green | Sonnet |
| 6 | Change and delete of scheduled transfers: edit types and `check`, `PaymentKind::ScheduledChange` in the VoP flow, HKCSL, `OrderOutcomeUnknown`, test bank | change/delete tests incl. VoP and outcome unknown | **Opus** (generalises `PaymentJob`, sets the edit API) |
| 7 | Change and delete of standing orders, following step 6 (HKCDN with details, HKCDL with the listed pain) | change/delete tests at both profiles | Sonnet |
| 8 | Live tooling `--change`/`--delete`; **stop: the owner runs 9.3–9.5**; then record results | bank pages, CHANGELOG, plan.md item removed | Sonnet |

Step 6 waits for step 5, because what a bank puts into the listed pain.001 decides how the change pain is built.

## 11. Open questions (a live run answers them)

Answered by the change and delete runs at DKB on 2026-12-01 (details in [banks/dkb.md](banks/dkb.md)):

- **5:** A change with the payee as listed gets `3091` on HKVPP and no result. The TAN follows in the same answer, with no HKVPA. Sending HKVPP did no harm.
- **6:** No new order ID, for either HKCSA or HKCDN.
- **8 and 14:** A delete is answered `0020` and needs no TAN (`3076`). The order is gone from the next listing in the same dialog, so it is not merely marked for deletion.
- **9:** Orders without flags could be changed and deleted; no 9010 or 9210 was seen.
- **12:** DKB takes HKCDL and HKCSL without order data.
- **13:** DKB takes HKCDN with `ReqdExctnDt` 1999-01-01 and the first date as listed.
- **New:** a changed order is missing from a listing in the same dialog (HKCSB `3010`, HKCDB without it) and is listed again a few minutes later.

Still open: 7 (an amount change inside the lead time), 10 (whether a v1 change keeps the v2 time of day: the schedule after the change was not compared), 11, 15 and 16, and everything at comdirect.


Answered by the listing runs of 2026-11-29 (DKB, four current accounts; comdirect, clearing account only):

1. **`ReqdExctnDt`:** at DKB it is a `<Dt>` without a future date (1999-01-01 or a past date, **unverified** which), and the first-date element carries the next execution. The next date is computed (4.2), and it equals that first date. comdirect: **unverified** (no current account). Whether HKCDN with 1999-01-01 is accepted (5) is still open.
2. **comdirect outside its UPD:** refused, HIRMG 9050 plus HIRMS 9380 twice ("… ohne Girokonto … nicht zulässig"), no TAN, the dialog goes on. Seen on the clearing account. A Girokonto whose UPD does not list the jobs is **unverified**.
3. **Web banking and app:** DKB lists a scheduled transfer made in web banking for the run; its standing orders already existed, of unknown origin. Standing orders made in web banking, and app-made orders, are **unverified**. comdirect: **unverified**.
4. **pain version and paging:** DKB answers in pain.001.001.09 when asked for it, on one page: no 3040, no 3041, 3010 when empty. DKB's HIPINS `J` listing takes HKTAN and is answered 3076 without a challenge. comdirect's 001.003.03: **unverified**.

Still open (steps 6 to 8):

5. Whether a change with the payee unchanged gets the payee check result (3090/RCVC) or 3091 at each bank, and whether comdirect again waives the TAN (as for its transfers). An untested outside client sends standing-order changes without HKVPP; if a bank answers HKVPP + HKCDN with 9xxx, sending HKVPP only for a changed payee becomes a profile field.
6. Whether HICDN/HICSA come with a new order ID, so the stored listing must be updated.
7. Whether a change of the amount alone inside the lead time is rejected (9210) or applies from the execution after next. The code list also has 9210 "Änderung des neu eingereichten Dauerauftrages erst am Folgetag möglich": the orders for the change runs are set up at least a day before.
8. Whether a delete is answered 0010 (marked) or 0020 (deleted), and whether the order still shows in the list until its date.
9. DKB sends no changeable or deletable flags on its orders: whether a change of every order is allowed by HICDNS alone, or refused per order. The flags are optional (Messages C.10.2.3.2): the BPD say which fields are changeable, and a per-order flag only narrows that for special kinds of order. So a missing flag leaves HICDNS/HICDLS in force, as 4.2 reads it, and the library refuses nothing because a flag is missing. A refusal of one order arrives as a return code after the order was sent. The spec's examples are 9010 ("zur Zeit nicht änderbar", "Änderung bei diesem Dauerauftragstyp nicht möglich", "bereits zur Löschung vorgemerkt", "Auftrag inkonsistent"), 9210 ("Wert nicht änderbar", "IBAN des Auftraggebers darf nicht geändert werden", "Auftragsidentifikation unbekannt") and 9160 ("Auftragsidentifikation fehlt"). They already arrive typed: `FinTSError::Bank` with `Category::Rejected` (9010, 9210) or `ClientFault` (9160), carrying the bank's text; a 9010 that is the only error is the one reported. The rustdoc of the change and delete jobs tells the caller to list again after one. The live runs: change only the amount of one listed DKB standing order, with a TAN, then of a second order of a different kind; delete an order made for the test, never a real one (also answers 8). Record DKB's wording of any 9010 or 9210.
10. DKB's HICDB v2 carries a time of day in "Dauerauftragsdetails"; the library lists with v1 and does not see it. The DKB change run lists again after the change and compares the schedule, to see whether a v1 change keeps it.
11. Whether DKB, which lists the next execution in the first-date element, refuses an unchanged first date that has become today or past (9210 "Datum liegt nicht in der Zukunft", code list for HKCDN, HKCDL and HKCSA). The library sends it as listed and checks no lead time on it; a listing taken on the execution day could trip this. If DKB does, a profile rule would refuse such a change before sending (or ask for a fresh listing).
12. Whether DKB takes HKCDL and HKCSL without order data (HICDLS and HICSLS `N`). The spec makes descriptor and pain optional then, but other clients have long sent them always, so the bare delete is the less exercised path. If DKB answers 9010 or 9050, a profile field "always send the order data" builds the pain from the listed order (listed version, 1999-01-01).
13. Whether DKB takes `ReqdExctnDt` 1999-01-01 in the HKCDN pain.001. The spec states only that the listed schema be used; the 1999-01-01 placeholder is the HKCCS rule. A 9150 or 9210 on the date would call for the next execution date there instead (a profile field).
14. Whether a delete answered 0010 ("zur Löschung vorgemerkt") leaves the order in the next listing, and a second change or delete then gets 9010 "bereits zur Löschung vorgemerkt". Such a 9010 would then mean "already being deleted", not a failure (with question 8).
15. Whether a bank lists a standing order with a structured purpose (`Strd`, an RF creditor reference). None is known; such an order is refused for change and for a delete with order data (`StructuredPurpose`). Keeping the `Strd` as listed would make it changeable.
16. Whether a bank refuses a first date off the schedule with 9210, or applies it as a lower bound (the first execution day on or after it). The library refuses it before sending, as the spec reads; a bank that takes it as a lower bound would allow a looser check.
17. Creating. **Answered for DKB (2026-12-27):** HICSE names an order ID, but the listing has a different one; HKCDE got none; the listing carries the end-to-end ID for both kinds. A new order is missing from listings in the same dialog for about a minute. Payee check and TAN run as for a transfer. A weekend date is taken without 3030 or 9210: the scheduled transfer moved to the Monday, the standing order kept its first date. A delete on the same day is taken. Open: comdirect, and other banks.
