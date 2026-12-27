# fints-client

Rust client for **FinTS 3.0**, the online-banking protocol of German banks (formerly HBCI). Read balances, transactions and securities holdings, send SEPA and instant transfers with the payee name check (Verification of Payee), list, change and delete standing orders and scheduled transfers, and create scheduled transfers. PIN/TAN only.

[![crates.io](https://img.shields.io/crates/v/fints-client.svg)](https://crates.io/crates/fints-client)
[![docs.rs](https://img.shields.io/docsrs/fints-client)](https://docs.rs/fints-client)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![MSRV 1.92](https://img.shields.io/badge/rustc-1.92+-orange.svg)

## Why fints-client

- **Proven to work with real banks.** Login, balances, transactions, depots and SEPA transfers with the payee check have run live. Good test coverage and recorded bank dialogs that replay offline keep it that way. See [Tested banks](#tested-banks).
- **Ships with a test bank.** It runs on your machine with app approval, typed TANs and transfers, so you can build and test without a real bank account. See [Try it without a bank](#try-it-without-a-bank).
- **Check your own bank with one command.** `scripts/try-bank.sh <bank code>` logs in read-only and lists what your bank accepted and refused.
- **Works in servers and apps.** When the bank asks for a TAN, the call returns and does not wait. Save the paused session and resume it later, even in another process.
- **Secrets stay out of logs and traces.** PIN, TAN, user ID and account numbers are masked in logs; traces also mask names, IBANs and amounts.
- **New and changed banks are easy to support.** A masked trace shows as a table where a bank differs, and a bank that needs more gets a small profile, not its own code path. See [Adding a bank](#adding-a-bank).

## Quick start

### Try it without a bank

Clone the repository and start the test bank:

```sh
cargo run -p fints-client-testbank --bin fints-testbank -- --tan decoupled
```

In a second terminal, run the example against it:

```sh
FINTS_BLZ=12345678 FINTS_USER=testuser1 FINTS_PIN=test-pin-1 FINTS_PRODUCT_ID=TEST \
  cargo run --features testbank --example sync_accounts
```

It logs in, waits for the test bank's app approval and reads balance and transactions of every account. [testbank/README.md](testbank/README.md) has the other TAN modes and bank models.

### In your project

```sh
cargo add fints-client
cargo add tokio --features full
```

```rust
use fints_client::jobs::{self, BankClient, Credentials, Step};
use fints_client::{bank_by_blz, Pin, ProductId, SessionState, UserId};

let config = bank_by_blz("12030000").expect("BLZ in the bank directory"); // DKB
let client = BankClient::new(config, ProductId::new("YOUR-PRODUCT-ID"));
let user = UserId::new("user");
let creds = Credentials::new(user.clone(), Pin::new("pin"));
let state = SessionState::new(&client.config().blz, &user); // or the one you stored

// Log in. A bank that wants an approval in its app answers `NeedTan`:
// the call has returned, and you decide how to wait.
let (mut dialog, mut step) = jobs::open(&client, &creds, &state).await?;
while let Step::NeedTan(challenge, resume) = step {
    println!("{}", challenge.challenge);
    wait_until(challenge.not_before).await; // your timer or UI
    step = dialog.poll(resume).await?; // a typed TAN goes to `dialog.submit_tan`
}
let Step::Done(opened) = step else {
    return Err("unexpected step".into());
};

let account = opened.value.accounts[0].account()?;
if let Step::Done(balance) = jobs::balance(&mut dialog, &account).await? {
    println!("{:?}", balance.value);
}
let state = dialog.end().await?; // store it for the next run
```

`YOUR-PRODUCT-ID` is the [product ID](#product-id) a real bank asks for. `wait_until` stands for your own waiting: the bank says in `not_before` when it wants to be asked. The BLZ (Bankleitzahl) is the German bank code, characters 5 to 12 of the IBAN. [`examples/sync_accounts.rs`](examples/sync_accounts.rs) is the complete version: typed TANs, choosing a TAN method, transactions, storing the state and freezing a dialog across a restart.

## What it can do

| Operation | Function | FinTS |
|---|---|---|
| Accounts and what each one allows | `jobs::open`, `Dialog::capabilities` | UPD, BPD (the bank's user and bank parameters) |
| Balance | `jobs::balance` | HKSAL |
| Transactions, booked and pending, with SEPA fields | `jobs::transactions` | HKCAZ (camt.052), HKKAZ (MT940, MT942) |
| Holdings of a securities account (depot) | `jobs::holdings` | HKWPD (MT535) |
| Depot transactions | `jobs::depot_transactions` | HKWDU (MT536) |
| Standing orders: list, change, delete | `jobs::standing_orders`, `jobs::change_standing_order`, `jobs::delete_standing_order` | HKCDB, HKCDN, HKCDL |
| Scheduled transfers: list, create, change, delete | `jobs::scheduled_transfers`, `jobs::create_scheduled_transfer`, `jobs::change_scheduled_transfer`, `jobs::delete_scheduled_transfer` | HKCSB, HKCSE, HKCSA, HKCSL |
| SEPA transfer, instant transfer | `jobs::transfer` | HKCCS, HKIPZ, pain.001 |
| Payee check (Verification of Payee) | part of `jobs::transfer` | HKVPP, HKVPA, pain.002 |
| TAN: app approval, typed TAN, photoTAN image, flicker code (passed through for you to render) | `Dialog::poll`, `Dialog::submit_tan` | HKTAN 5 to 7 |
| Pause a dialog and resume it in a new process | `Dialog::freeze`, `Dialog::thaw` | |

**Not supported:** HBCI chip cards and RDH keys, creating standing orders, direct debits, statement PDFs and the postbox, the savings banks' proprietary credit-card bookings and depot history. No UI and no storage: those are yours.

Cargo features: `http` (default, HTTPS transport with reqwest and rustls; without it you supply the transport), `trace` (masked recordings), `testbank` (registers the local test bank as a bank) and `tooling` (the protocol internals).

## Product ID

Banks answer only clients registered with the Deutsche Kreditwirtschaft (DK). Each registered product gets a product ID that goes into every message, and **fints-client ships with none**: an ID belongs to the product that uses it, not to the library. Register your app at [fints.org](https://www.fints.org/de/hersteller/produktregistrierung) and pass the ID to `BankClient::new`. Until then you can run everything against the [test bank](#try-it-without-a-bank), which accepts any ID.

## Tested banks

| Bank | Login | Accounts | Depot | Transfer | Payee check |
|---|---|---|---|---|---|
| DKB | ✅ | ✅ | ? | ✅ | ✅ |
| comdirect | ✅ | ✅ | ✅ | ✅ | ✅ |
| Consorsbank | ✅ | ✅ | ✅ | ✅ | — |

✅ ran live in November 2026, ? not yet tested, — the bank does not offer it over FinTS. Since 2026-12-08 Consorsbank rejects a transfer that comes without a payee check (`9010`), and this version sends none there: its transfer ran live in November and does not go through now. Accounts means balance and transactions of every account the bank lists with an IBAN; a transfer means one 1.00 EUR SEPA transfer. What each bank does differently is written down in [docs/banks.md](docs/banks.md).

**Your bank is not listed?** The bank directory knows the server of about 1,700 bank codes, among them the Volksbanks, Deutsche Bank, Commerzbank and HypoVereinsbank. fints-client follows the specification and each bank's own parameter data, so many should work without any change. One read-only run tells you: see the next section.

## Adding a bank

Checking a bank takes one script and no code:

```sh
scripts/try-bank.sh --dry-run        # rehearse against the local test bank
scripts/try-bank.sh sparkasse köln   # find your bank's BLZ
scripts/try-bank.sh 37050198         # log in, read every account, record, replay
```

It needs your [product ID](#product-id), asks for your user ID and PIN with hidden input and only reads. You get:

- **A summary table** with one line per message: the orders sent, their versions and the bank's return codes. It shows what the bank accepted and where it refused.
- **A masked trace** of the whole dialog in one JSON file. It holds no PIN, name, IBAN, text or amount, only the bank's messages and how many bookings of which kind you have.
- **A regression test.** The test bank replays the trace offline, so your bank stays covered.

If the bank accepted everything, it works as it is. If not, the table shows where, and the bank gets a small profile of data. Either way, open a [bank report](https://github.com/cgrossde/fints-client/issues/new?template=bank-report.yml) with the table and attach the trace if you like. [docs/adding-a-bank.md](docs/adding-a-bank.md) has the details.

## How it is built

[![The components of fints-client: your application on top, the modules of the crate in the middle, a bank or the test bank below](docs/architecture.svg)](https://cgrossde.github.io/fints-client/)

One crate, layers pointing downwards only: about 20,000 lines of library code, with 107 segment versions declared as Rust structs by a derive macro. The rest of the repository is tests (over 900), the synthetic test bank and replay fixtures. [docs/architecture.md](docs/architecture.md) explains each layer, the [interactive architecture page](https://cgrossde.github.io/fints-client/) lets you click through the components and three typical flows, and [docs/README.md](docs/README.md) lists every document from overview to detail.

## Inspired by

- **[fints-rs](https://github.com/floffel/fints-rs)** (Rust, MIT): fints-client began as a fork of it and has since been rewritten. The caller-driven dialog with state handed back to the caller comes from there.
- **[hbci4java](https://github.com/hbci4j/hbci4java)** (Java, LGPL): the idea that bank quirks belong in data.
- **[python-fints](https://github.com/raphaelm/python-fints)** (Python, LGPL): declarative segment definitions with one generic codec, and TAN and payee check as returned values.

From the two LGPL projects only ideas were taken, no code, tests or data; everything else was written from the FinTS specification and observed bank behaviour.

## Contributing

The most useful contribution is a bank: run [`scripts/try-bank.sh`](scripts/try-bank.sh) and send the summary. For code, read [CONTRIBUTING.md](CONTRIBUTING.md). Report a security problem as [SECURITY.md](SECURITY.md) describes.

## Licence

[MIT](LICENSE)
