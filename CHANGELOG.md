# Changelog

What changed for users of the library, newest first. New entries go under `Unreleased`; they move under a version and date when that version is released. How the library works today is in [docs/](docs/README.md).

## Unreleased

## 0.4.1 — 2026-12-27

### Fixed

- XML from the bank in ISO-8859-1, ISO-8859-15 or Windows-1252 is read in the charset it declares: camt statements (ISO-8859-1 seen live), listed standing orders and scheduled transfers (pain.001) and payee check reports (pain.002). Before, the first umlaut failed the whole document, for a statement with `CAMT parse error: bad text`. A document that is valid UTF-8 is read as UTF-8 whatever it declares; any other charset is an error that names it. Nothing to do.

## 0.4.0 — 2026-12-27

### Added

- Creating a scheduled transfer: `jobs::create_scheduled_transfer` (HKCSE) takes a `NewScheduledTransfer` (a `Transfer` and an `execution_date`) and returns `OrderCreated`: the order ID when the bank names it, the end-to-end ID as sent, `OrderStatus` and the payee check result. It runs like a transfer (payee check where the bank requires it, TAN, never resent, `PaymentOutcomeUnknown` when the outcome is unclear). `NewScheduledTransfer::check` refuses, before anything is sent, a date outside the bank's lead time, a bank that does not offer the job, `Instant::Require`, and whatever `Transfer::check` refuses. Tried at DKB.
- Creating a standing order: `jobs::create_standing_order` (HKCDE) takes a `NewStandingOrder` (a `Transfer` and a `Schedule`, with or without a last date) and runs and ends as the job above. `NewStandingOrder::check` refuses, before anything is sent, a bank that does not offer the job, an interval or execution day outside the bank's lists or not fitting the unit, a first date outside the lead time or off the schedule, a last date before the first, `Instant::Require`, and whatever `Transfer::check` refuses. Tried at DKB.
- `StandingOrderRules::create` (`StandingOrderCreateRules`, HICDES): lead time, intervals and execution days for a new standing order; `None` when the bank does not offer it. `JobKind::CreateStandingOrder` reports support, UPD and TAN per account.
- `ScheduledTransferRules::create`: the bank's lead time in days (HICSES) for a new scheduled transfer, to limit a date picker; `None` when the bank does not offer it. `JobKind::CreateScheduledTransfer` reports support, UPD and TAN per account.
- `scripts/try-bank.sh <BLZ> --standing-orders --create` creates one real scheduled transfer or standing order, step by step, and lists the account until the bank shows it. Delete the order afterwards with `--delete`.
- `OrderCreated::end_to_end_id` is how to find a new order in a listing: at DKB the listed order ID differs from the one returned (or none is returned), and the order shows after about a minute, with dates the bank may have moved.
- A trace (feature `trace`) masks HKCSE, HICSE, HKCDE and HICDE and names the account of the exchange.

### Changed

- `AnyResume` and `ResumeKind` gain `OrderCreate`: a `match` over them needs an arm. `JobKind::ALL` has fifteen entries. `TransferField` gains `Instant`.
- `ScheduledTransferRules` has the new field `create`: code that builds the value must set it, and a stored one no longer loads; read it again from `Capabilities`. `Capabilities::scheduled_transfers` is now also `Some` at a bank that offers creating (HICSES) but not listing (HICSBS): ask `JobKind::ScheduledTransfers` whether it lists.
- `StandingOrderRules` has the new field `create`: code that builds the value must set it, and a stored one no longer loads; read it again from `Capabilities`. `Capabilities::standing_orders` is now also `Some` at a bank that offers creating (HICDES) but not listing (HICDBS): ask `JobKind::StandingOrders` whether it lists.
- A paused dialog's format is now `fints-client-paused/6` (a paused job can be a new order). A `PausedDialog` stored by 0.3 no longer loads (`FinTSError::StateFormat`): let such a pause run out or finish it with 0.3 before upgrading.

## 0.3.0 — 2026-12-11

### Added

- `trace::ExchangeSummary::received`: the answer's segments other than the envelope, HIRMG and HIRMS, as `CODE:version` in wire order (e.g. `HIVPP:1`, `HITAN:7`). Nothing to do; read it to show which segments an answer held.

### Changed

- `trace::ExchangeSummary::global` and `segment` are now `Vec<ReturnCode>` (feature `trace`), read by the same reader the protocol uses, with the reference element and the parameters the bank sent. Replace `code.code` (a `String`) with `code.code.as_str()`; for `segment`, which held `(String, Code)` tuples, take the request segment from `Scope::Segment { order, .. }` (`None` where the table printed `?`). Codes in a recorded trace are masked: parameters and reference elements lose words of six or more digits and IBAN-like words, as the text already did. An HIRMG or HIRMS the codec rejects now sets `error` (`(unreadable HIRMS: …)`) and marks the exchange failed, as the protocol does; its codes are still listed, read without the codec's limits. The summary table is otherwise unchanged.
- Trace file (`fints-client-trace/4`): an exchange's `error` now also holds what makes its response unreadable (`(unreadable response)`, `(unreadable HIRMS: …)`) and is then a derived field that `Trace::from_json` checks; before it was null whenever there was a response. A trace with such an exchange written by an earlier version no longer loads: record it again. Other traces load as before.

### Removed

- `trace::Code` (code and text of a return code in an `ExchangeSummary`). Use `fints_client::ReturnCode`, which `ExchangeSummary::global` and `segment` now hold.

## 0.2.0 — 2026-12-01

### Added

- Listing standing orders and scheduled transfers: `jobs::standing_orders` (HKCDB) and `jobs::scheduled_transfers` (HKCSB) return a `Listing` of `StandingOrder` or `ScheduledTransfer`: the payee, amount and purpose from the order's pain.001 (pain.001.001.09 or 001.003.03), the schedule, the next execution (the bank's date when its pain.001 carries a future one, else computed by `Schedule::next_on_or_after` and marked `computed`), and the bank's changeable/deletable flags. A payee BIC that does not parse is read as absent. An order that cannot be read goes to `Listing::unreadable` with its segment and error; the others are still listed. Both jobs page through 3040 and pause for a TAN like the other read jobs.
- Changing and deleting scheduled transfers: `jobs::change_scheduled_transfer` (HKCSA) takes a `ScheduledTransferEdit` from `ScheduledTransfer::edit()` (change `payment` and `execution_date`, keep the rest) and returns `OrderChanged` (the order ID, the previous one when the bank gives a new one, `OrderStatus`, the payee check result). `jobs::delete_scheduled_transfer` (HKCSL) takes the listed `ScheduledTransfer` and returns `OrderDeleted`; it sends the order data when the bank's HICSLS asks for it. A change runs the payee check where the bank requires it, like a transfer; both pause for a TAN. `ScheduledTransferEdit::check` checks only the payment fields you change (a field left as the bank listed it goes out as listed, even when it breaks the rules for a new transfer); it and `ScheduledTransfer::check_delete` refuse, before anything is sent, a date outside the bank's lead time, an order the bank marks not changeable or not deletable, a job the bank does not offer, and an order without ID. A bank refusing one order (9010, 9210) is `FinTSError::Bank`; list the orders again. Both are recorded in `Capabilities` as `JobKind::ChangeScheduledTransfer` and `JobKind::DeleteScheduledTransfer`.
- Changing and deleting standing orders: `jobs::change_standing_order` (HKCDN) takes a `StandingOrderEdit` from `StandingOrder::edit()` (change `payment` and `schedule`) and returns `OrderChanged`; `jobs::delete_standing_order` (HKCDL) takes the listed `StandingOrder` and returns `OrderDeleted`. Both run like the scheduled-transfer jobs above (payee check where the bank requires it, TAN, the listed details sent back as the bank listed them). `StandingOrder::editable(&rules)` says which fields the bank lets change, for the UI. `StandingOrderEdit::check` refuses, before anything is sent, a changed field the bank does not let change, a changed interval or execution day the bank does not offer or that does not fit the unit, a changed first date outside the bank's lead time, a first date that is not an execution day of the schedule (when the edit changes the first date, interval or day) and a last date before the first or in the past; values you leave as listed are not checked. An order whose purpose the bank lists as a structured creditor reference is neither changed nor deleted with its order data (`InvalidReason::StructuredPurpose`): the library writes free text only. `StandingOrder::check_delete` refuses an order without ID, one the bank marks not deletable, and a bank without HKCDL. New `JobKind::ChangeStandingOrder` and `JobKind::DeleteStandingOrder`.
- Tried live at DKB (2026-12-01): an amount change of a standing order and of a scheduled transfer, and a delete of each. Right after a change, DKB leaves the changed order out of a listing in the same dialog for a few minutes. To check a change, list again later.
- `FinTSError::OrderOutcomeUnknown { order, order_id }` (`Category::OutcomeUnknown`): a delete (of a scheduled transfer or a standing order) went out and its answer was lost or unreadable. List the orders again to see whether it was carried out. A lost answer to a change is `PaymentOutcomeUnknown`, as for a transfer.
- `Capabilities::standing_orders` and `Capabilities::scheduled_transfers`: the bank's rules for changing and deleting them (HICDNS, HICDLS, HICSAS, HICSLS), bank-wide.
- A trace (feature `trace`) names the account of HKCDB, HKCDN, HKCDL, HKCSB, HKCSA and HKCSL exchanges (`Exchange::account`), as it does for balances and transactions.

### Changed

- `JobKind` gains `StandingOrders`, `ScheduledTransfers`, `ChangeScheduledTransfer`, `DeleteScheduledTransfer`, `ChangeStandingOrder` and `DeleteStandingOrder` (so `JobKind::ALL` has thirteen entries). `AnyResume` gains `StandingOrders`, `ScheduledTransfers`, `OrderChange` and `OrderDelete`, and `ResumeKind` the same: a `match` over them needs arms for these. `Cancelled` gains `DeleteSubmitted { order_id }` (a cancel at a delete's TAN; the bank may still carry the delete out), and `TransferField` and `InvalidReason` gain variants (`ExecutionDate`, `OrderId`, `Schedule`, `FirstExecution`, `LastExecution`; `NotChangeable`, `NotOffered`, `OutsideLeadTime`, `OffSchedule`, `StructuredPurpose`, `Missing`): an exhaustive `match` over them needs arms. `Capabilities` has the two new fields above; code that builds a `Capabilities` value must set them.

- A paused dialog's format is now `fints-client-paused/5` (the paused job records whether its order was already sent again). A `PausedDialog` stored by 0.1 no longer loads (`FinTSError::StateFormat`): let such a pause run out or finish it with 0.1 before upgrading.

### Security

- Return-code texts (HIRMG, HIRMS) lose every word of six or more digits in the log and in traces (an alias there), as they already lost IBAN-like words. comdirect quotes the user ID in the text of a 9380 answer, so the user ID reached the log and the summary table of a trace. A BLZ or a date written without dots in such a text is hidden too.

### Fixed

- A read job (balance, transactions, holdings, listings) whose TAN answer carries neither its data nor 3010 is sent again once, as before, but no longer again and again: a second answer without data ends the job with `FinTSError::InvalidResponse` (the data is missing; it is not reported as an empty or, on a later page, partial result). Such a bank used to ask for a TAN for every repeat. An empty answer with 3010 is still an empty result.

- A return code's text longer than the 80 bytes the spec allows is read instead of failing the whole answer. DKB sends such a text when a login fails; the error was "response codes unreadable … too long: 93 bytes, at most 80 allowed", and the bank's message was lost. You now get the return code and its full text.
- The warning "HNHBK states N bytes, the answer has M bytes" no longer fires on every encrypted answer. The size in HNHBK counts the message with its PIN/TAN envelope, but the check counted the answer after the envelope was opened, so every answer looked 100 to 150 bytes short. The check now runs on the answer as it arrived (in `transport`), and the warning's log target moves from `fints_client::protocol` to `fints_client::transport`.

## 0.1.0 — 2026-11-23

Initial release. Validated live at DKB, comdirect and Consorsbank: login, balances and transactions of every account, a SEPA transfer, and the payee check where the bank offers it (DKB, comdirect); holdings at comdirect and Consorsbank.
