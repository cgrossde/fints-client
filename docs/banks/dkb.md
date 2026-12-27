# DKB

Part of the [bank list](../banks.md). Anything not confirmed by a live run or the bank itself is marked **unverified**.

Bank code 12030000, server `https://fints.dkb.de/fints`, BIC `BYLADEM1001`.

## TLS

- The server certificate chains to *Sectigo Public Server Authentication Root E46*. Older trust stores don't include it, so the connection fails with a certificate error.
- For fints-client: rustls with current root certificates (or the OS trust store) avoids this.

## Login and SCA

- Decoupled approval in the DKB app at login (3955, 3956, then 3920/0900; trace 2026-11-17): one approval per dialog, approved after the first status poll.
- **Every new dialog is a new push.** Our live runs got `3955` on every login, not `3076`. User reports conflict on whether a stored session logs in again without approval; the exemption is the bank's choice. Do not promise a sync without approval, and poll a pending login with HKTAN S in the same dialog rather than opening a new one.
- **`9040` after too many challenges** (user report, **unverified**): DKB answers `9040` when the TAN method is locked for the day after too many requested challenges; in bad cases the app session ended too. The library reports it as `Category::AuthenticationRefused`: do not start another login on your own.
- A 3920 that allows only 910 and 913 (chipTAN) means the user has no app device registered (user report 2025-02, **unverified**). The library then selects chipTAN; the user needs a generator or must register the app.
- The BPD offers HITANS 6 (910, 913) and 7 (940, 910, 913); 3920 allows only 940 (live 2026-11-17). The client picks HKTAN 7, the highest version listing the chosen method (PIN/TAN B.4); seen live, no risk. The test bank model offers both.
- The synchronisation dialog goes without HKTAN, the personalised init then sends `HKTAN:5:7` with HKIDN: seen live 2026-11-17.

## Account list (UPD)

- UPD version 0 (dialog-only): every dialog receives it again (trace 2026-11-17). Kontoart on every account.
- **No BIC** on any account. Fill it from the bank code.
- **Credit cards have no IBAN.** The UPD entry (account type 50) has a 16-digit account number and a 30-character subaccount token. The bank allows HKSAL, HKKAZ and HKCAZ for the card, but HKSAL v8 and HKCAZ cannot address it by IBAN. DKB doesn't offer the proprietary DKKKU (no `DIKKUS` in the BPD) either.
- **Nothing in the UPD links a card to its settlement account.** All accounts share one customer ID. The card's bookings appear on the current account it settles against.
- **Card addressing: national-only KTI (live 2026-11-18).** HISPAS 1-3 say `N:J:N` (national account data allowed). With that, the client sends KTI as `::<number>:<sub>:280:<blz>` (IBAN and BIC empty; Messages B.3.2) for HKSAL 8 and HKCAZ 1, and refuses with `AccountNotAddressable` when HISPAS says `N`. The checking accounts take the six-part KTI. In the 2026-11-18 trace the card (account #5, Kontoart 50, no IBAN) answered HKSAL 8 and HKCAZ 1 with 0020: balance and transactions were read, no 9xxx.
  - Open: whether the card's bookings duplicate those of its settlement account.
- BPD job versions seen: HISALS v6/v7/v8, HIKAZS v6/v7, HICAZS v1.

- **Loan accounts** have not been delivered over FinTS since DKB's server migration in 2024-11 (user report, **unverified**).

## Account types

- DKB sends FinTS account type 1 (current account) for Tagesgeld accounts as well. Only the product name (`Tagesgeld`) tells them apart. Credit cards have type 50.
- No overdraft limit in the UPD.

## Balances

- Booked balance and credit line. No available balance, no pending balance.

## Transactions

- **Storage period:** HIKAZS v6/v7 360 days, HICAZS v1 450 days (live trace). The library clamps an older `from` to it (`ClientWarning::RangeClamped`).
- CAMT (HKCAZ) works and includes pending bookings. Every booking carries the structured SEPA fields: counterparty IBAN/BIC, end-to-end reference, mandate reference, creditor ID, purpose code (ISO 20022, e.g. card payment, standing order).
- The HICAZ answer is a camt.052.001.08 document (requested `.08`, live 2026-11-17); comdirect's answer is a .08 document too, so the .08 field mapping is seen at two banks.
- The purpose arrives as one line, not split into 27-character fragments as in MT940.
- Pending bookings often lack the counterparty IBAN (card payments).
- The bank's own booking reference is present and unique on every booking of the current accounts, pending ones included. It sits at entry level (`Ntry/AcctSvcrRef`), never in `TxDtls/Refs`, and each entry has exactly one `TxDtls` (fints-client trace 2026-11-17, shape only: the values are masked, so uniqueness could not be rechecked there). The credit card's camt entries carry no `AcctSvcrRef` at all (same trace, 16 booked and 3 pending). **Unverified** whether a pending booking keeps its reference when it gets booked.
- Not sent: ultimate debtor/creditor, original amount and currency, fees.
- Live 2026-11-19: 5 accounts, 183 bookings since 2026-10-01. A pending booking can come without a value date (one of two). A booking without `Ustrd` has no purpose: fints-client does not take the booking text (`AddtlNtryInf`) as one.

## For the bank profile

- Profile entry (`src/banks/table.rs`, 12030000): `booking_id = BookingIdSource::CamtEntryAcctSvcrRef`. A booked camt entry (`Sts` `BOOK`) gets its entry-level `AcctSvcrRef` as `Transaction::booking_id`. Pending entries get `None`, because a pending booking does not keep its reference when it is booked. Card bookings get `None` (no reference). MT940 (HKKAZ) gets `None`. A reference on two entries of one statement is dropped from both. `bank_reference` is unchanged. Tests: `booked_entries_get_their_entry_reference_as_booking_id` (`src/camt.rs`), `statement_booking_ids_follow_the_rule_on_booked_camt_only` (`src/jobs.rs`), the DKB run in `tests/bank_profiles_test.rs`.
  - Seen live (hashed dumps of 2026-11-19 and 2026-11-20, compared by hash): the two bookings pending on the first day were booked on the second, each under a new `AcctSvcrRef`; neither pending reference appeared again. The booking date changed too, and one of the two (matched by amount alone) also came with another counterparty name. The references of the 181 booked entries of the first day were all unchanged on the second.
- Offline model: `testbank/src/profiles.rs` (`dkb()`); behaviour test `dkb_standard_run_sends_hksal_8_and_hkcaz_1_per_account` in `tests/bank_profiles_test.rs` (decoupled login, HKSAL 8 and HKCAZ 1 with HKTAN, the card with the national-only KTI).
- Credit cards without IBAN: the library sends the national-only KTI when HISPAS allows (generic rule in `kti`, no profile entry); the caller may still skip them.
- Missing BIC: generic, filled from the directory by bank code.
- Classify savings accounts by product name when the account type says current account: the caller's job, not the library's.
- The caller's job: de-duplicate booked rows by `booking_id`. The pending list of each sync is complete (`Pending::Reported`): replace the stored pending rows with it rather than matching them, since a booking gets a new reference, date and sometimes counterparty name when it is booked.

## Payments (live 2026-11-18, 1.00 EUR test)

- **Card read:** the Visa credit card (Kontoart 50, no IBAN) answers HKSAL and HKCAZ with `0020` and HKTAN with `3076` (national-only KTI, as for the other accounts): balance and 16 transactions. The UPD allows HKCAZ, HKKAZ and HKSAL for it.
- **Login:** `HKIDN + HKVVB + HKTAN(4, HKIDN)` gets `3955` and `0030`; the status requests HKTAN(S) get `3956` twice, then `3920` + `0900`. Every answer carries HIRMG `3060` and `0010`.
- **Reads per account:** `HKSAL:8 + HKTAN(4, HKSAL)` and `HKCAZ:1 + HKTAN(4, HKCAZ)` get `0020` on the order and `3076` on HKTAN.
- **Transfer (HKCCS):** message 1 `HKVPP:1 + HKCCS:1 + HKTAN(4, HKCCS)` is answered `3090` on HKVPP and `3945` on HKTAN. The result comes as pain.002 with `RVMC` (close match) and the registered name. Message 2 `HKVPA:1 + HKCCS:1 + HKTAN(4, HKCCS)` gets `0010` on HKVPA, `3955` and `0030` on HKTAN; the decoupled status request HKTAN(S) gets `0010`. Receipt status `Accepted`.
- **Second run:** one letter of the name mistyped also gave `RVMC`. The user cancelled at the confirmation; the client sent HKEND and nothing was executed.
- **No match:** a clearly wrong payee name gave `RVNM` in the same shape (`3090` on HKVPP, `3945` on HKTAN). The user cancelled at the confirmation; the client sent HKEND, answered `0100`, and nothing was executed.
- **Clean match (live 2026-11-20):** message 1 `HKVPP:1 + HKCCS:1 + HKTAN(4, HKCCS)` gets `3090` and `0025 Keine Namensabweichung` on HKVPP and `3945` on HKTAN; the pain.002 result is `RCVC`. The bank still wants the second message: `HKVPA:1 + HKCCS:1 + HKTAN(4, HKCCS)` gets `0010` on HKVPA, `3955` and `0030` on HKTAN; the status request HKTAN(S) gets `0010`. The transfer was executed.
- **No match again (live 2026-11-20):** `RVNM` with `3090` alone on HKVPP (no `0025`); cancelled at the confirmation, HKEND, nothing executed.
- **Not seen yet:** `RVNA`, an instant payment (HKIPZ).
- HKCCS 1 with pain.001.001.03 and .001.09; HKIPZ 1 and 2 with pain.001.001.09 only (conversion to a standard transfer not allowed); HIIPSS minimum wait 5 seconds. HIPINS: HKCCS and HKIPZ need a TAN, HKIPS, HKVPP and HKVPA do not.
- Payee check (HIVPPS): delivery `Complete`, plain explanation text, result as pain.002.001.10 (URN), required for 14 orders including HKCCS and HKIPZ.
- TAN method: decoupled (`DKB App`); the confirmation of a payment is polled with HKTAN.
- Offline model: `profiles::dkb()` (`vpa_answer` 0010); test `dkb_close_match_confirms_then_decoupled_tan` in `tests/payments_test.rs`.

## Standing orders and scheduled transfers (live 2026-11-29 listing, 2026-12-01 change and delete, 2026-12-27 create)

- HKCDB 1 and HKCSB 1 on all four current accounts: the UPD lists both, and both are answered. Seven standing orders on two accounts and one scheduled transfer, each listing on one page: no 3040, no 3041. An account without orders gets `3010`.
- **No TAN.** HIPINS says `J`, so HKTAN (process 4) goes with each listing, and DKB answers `3076` with no challenge. Profile: `TanRule::AsHipins`. Only the login asked for an app approval.
- Answered in **pain.001.001.09**, as the descriptor and the document namespace, when asked for it. HISPAS also lists .03, which the client does not ask for.
- **The first-date element holds the next execution.** Every order's "erste Ausführung" lay ahead (December 2026 to March 2027), also for orders that have run for years. `ReqdExctnDt` is present as `<Dt>` but holds no future date: 1999-01-01 or a past date (the masked trace does not tell which; **unverified**). So the next date is computed from the schedule, and for these orders it equals the first date. For a scheduled transfer, `ReqdExctnDt` is its execution date.
- No changeable, suspendable or deletable flags (HICDB 1 elements 7 to 9 empty). The bank's rules come from HICDNS/HICDLS only. Order IDs are UUIDs (36 characters).
- A scheduled transfer made in web banking for the run is listed. The listed standing orders already existed; where they were made is not known. Orders made through FinTS are listed too (below). Orders made in the banking app are **unverified**.
- The scheduled transfer made for the listing run was deleted in web banking afterwards.

Change and delete (live 2026-12-01, one 1.00 EUR standing order and one scheduled transfer made in web banking the day before, on one current account):

- **Change, amount only.** HKCSA 1 and HKCDN 1, each in `HKVPP:1 + order + HKTAN(4, order)`. The payee was as listed, and DKB answered HKVPP with `3091` "VOP-Ausführungsauftrag nicht benötigt" and no result. HKTAN got `3955` and `0030` in the same answer, so there was no payee confirmation and no HKVPA. After the release in the app, HKTAN(S) got `0010` "Auftrag entgegengenommen". There was no new order ID.
- **HKCDN** went out with the listed details: the first date was the listed next execution, unchanged, and the pain.001 carried `ReqdExctnDt` 1999-01-01. DKB took it, and the order was listed again a few minutes later, before its delete. For the scheduled transfer, web banking and a later listing showed 1.01 EUR with the date unchanged. For the standing order, the schedule after the change was not compared (**unverified**).
- **A changed order drops out of the listing for a while.** A listing in the same dialog, right after the change, no longer had the changed order: HKCSB answered `3010`, and HKCDB omitted the order. A listing a few minutes later showed it again with the new amount. So a client compares a change with a later listing, not one in the same dialog.
- **Delete without order data.** HKCDL 1 and HKCSL 1 went out with the order ID only (HICDLS and HICSLS `N`). DKB answered `0020` "Auftrag ausgeführt" and HKTAN `3076`: no TAN, although HIPINS says `J`. The order was gone from the next listing in the same dialog.
- No 9010 or 9210 was seen. Orders without changeable or deletable flags could be changed and deleted.
- Offline model: `profiles::dkb()` (`payee_check_skipped_when_unchanged`, HKCDL and HKCSL `TanRule::Exempt`). Tests: `dkb_changes_a_scheduled_transfer_with_payee_check_and_tan`, `dkb_changes_a_standing_order_amount` and `delete_scheduled_transfer_without_and_with_order_data` in `tests/standing_orders_test.rs`.
- **Unverified:** a change of the payee, the schedule or the dates; a change inside the lead time; an order whose next execution is today or past (open question 11); app-made orders.

Create (live 2026-12-27, one scheduled transfer and one standing order on one current account, each deleted the same day):

- **Flow as for a transfer:** payee check (match), app approval, then `0010`: `OrderStatus::Accepted`. For the standing order HKVPP got `3090` and `0025`, HKTAN `3945`; the order went again with HKVPA (`0010`) and HKTAN got `3955`.
- **A new order takes about a minute to be listed.** Listings in the same dialog did not have it at 0 to 47 s (scheduled transfer) and 0 to 32 s (standing order); the next ones, at 56 s and 57 s, did. One run each, so not an upper bound.
- **Only the end-to-end ID finds a new order.** Both kinds are listed with the `EndToEndId` as sent. HICSE names an order ID, but the listing has a different one; HKCDE got no order ID. So a delete needs the ID from the listing, not the one from creating.
- **Dates may come back changed.** The scheduled transfer was sent for a Sunday and listed for the Monday after. The standing order's first date, also a Sunday, was listed as sent. Its last date was listed as the last execution on or before the date sent: every two months on the 10th, 2027-09-03 sent, 2027-07-10 listed.
- **Delete on the same day works:** HKCSL and HKCDL got `0020` and HKTAN `3076`, no TAN, and the order was gone from the next listing.
