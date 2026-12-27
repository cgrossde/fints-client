//! The loop a caller writes around a job, shared by the examples that send
//! orders (`transfer`, `standing_orders`): prompts, typed TAN, app
//! approval, payee check confirmation and polling. Payee data the bank
//! reports (registered names) go to `secrets`, which the trace must not
//! hold.

use std::io::{BufRead as _, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};

use fints_client::jobs::{
    Cancelled, Completed, Dialog, JobValue, PayeeOutcome, Step, TanKind, VopResult,
};
use jiff::Timestamp;

pub fn read_line() -> String {
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line.trim().to_string()
}

pub fn ask(prompt: &str) -> String {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    read_line()
}

/// Reads a line without echo (`stty`), falling back to visible input when
/// there is no terminal.
pub fn ask_hidden(prompt: &str) -> String {
    let hidden = std::process::Command::new("stty")
        .arg("-echo")
        .status()
        .is_ok_and(|s| s.success());
    let line = ask(prompt);
    if hidden {
        let _ = std::process::Command::new("stty").arg("echo").status();
        eprintln!();
    }
    line
}

pub async fn sleep_until(at: Option<Timestamp>) {
    if let Some(at) = at
        && let Ok(wait) = std::time::Duration::try_from(at.duration_since(Timestamp::now()))
    {
        eprintln!("  waiting {} s as the bank asks", wait.as_secs() + 1);
        tokio::time::sleep(wait).await;
    }
}

pub fn describe(outcome: &PayeeOutcome) -> String {
    match outcome {
        PayeeOutcome::Match => "match".into(),
        PayeeOutcome::CloseMatch { registered_name } => format!(
            "close match; registered name: {}",
            registered_name.as_deref().unwrap_or("(not given)")
        ),
        PayeeOutcome::NoMatch => "NO MATCH".into(),
        PayeeOutcome::NotApplicable { reason } => format!(
            "no check possible: {}",
            reason.as_deref().unwrap_or("(no reason given)")
        ),
        PayeeOutcome::Pending => "still pending".into(),
        PayeeOutcome::OtherId { id_name, outcome } => {
            format!("checked against {id_name}: {}", describe(outcome))
        }
    }
}

pub fn show_vop(result: &VopResult) {
    if result.payees.is_empty() {
        eprintln!("  the bank reported no payee");
    }
    for p in &result.payees {
        eprintln!(
            "  payee {} (name sent: {}): {}",
            p.iban,
            p.requested_name,
            describe(&p.outcome)
        );
    }
    for note in &result.notes {
        eprintln!("  note: {note}");
    }
}

/// Registered names of a result: they are payee data too.
pub fn registered_names(result: &VopResult, into: &mut Vec<(&'static str, String)>) {
    fn walk(outcome: &PayeeOutcome, into: &mut Vec<(&'static str, String)>) {
        match outcome {
            PayeeOutcome::CloseMatch {
                registered_name: Some(n),
            } => into.push(("registered name", n.clone())),
            PayeeOutcome::OtherId { id_name, outcome } => {
                into.push(("other ID", id_name.clone()));
                walk(outcome, into);
            }
            _ => {}
        }
    }
    for p in &result.payees {
        walk(&p.outcome, into);
    }
}

/// Set by [`drive`] when the bank asked for a TAN; a caller that reports
/// it clears it before the job.
pub static TAN_ASKED: AtomicBool = AtomicBool::new(false);

/// Answers every step until the job is done: typed TAN, app approval, payee
/// check confirmation and polling. The library never sleeps or asks; this
/// is the loop a caller writes.
pub async fn drive<T: JobValue>(
    dialog: &mut Dialog,
    mut step: Step<T>,
    secrets: &mut Vec<(&'static str, String)>,
) -> fints_client::Result<Option<Completed<T>>> {
    loop {
        step = match step {
            Step::Done(done) => return Ok(Some(done)),
            Step::VopPending(wait, resume) => {
                eprintln!(
                    "The payee check is not finished (poll {}).",
                    wait.polls_done
                );
                sleep_until(wait.not_before).await;
                dialog.poll(resume).await?
            }
            Step::NeedVopConfirmation(confirmation, resume) => {
                eprintln!("\nThe payee check is not a clean match:");
                show_vop(&confirmation.result);
                registered_names(&confirmation.result, secrets);
                if let Some(text) = &confirmation.explanation {
                    eprintln!(
                        "Bank's explanation{}:\n{text}",
                        if confirmation.explanation_markup {
                            " (with markup)"
                        } else {
                            ""
                        }
                    );
                }
                if let Some(until) = confirmation.valid_until {
                    eprintln!("The check is valid until {until} (bank time).");
                }
                if ask("confirm? [y/N] ").eq_ignore_ascii_case("y") {
                    dialog.confirm_vop(resume).await?
                } else {
                    match dialog.cancel(resume)? {
                        Cancelled::NothingSent => {
                            eprintln!("Cancelled; nothing was sent for execution.")
                        }
                        Cancelled::OrderSubmitted {
                            end_to_end_id,
                            message_id,
                        } => eprintln!(
                            "Cancelled, but the order is at the bank and may still execute: \
                             check the account (end-to-end ID {end_to_end_id}, message ID {message_id})."
                        ),
                        Cancelled::DeleteSubmitted { order_id } => eprintln!(
                            "Cancelled, but the delete is at the bank and may still be carried \
                             out: list the orders again (order ID {order_id})."
                        ),
                    }
                    return Ok(None);
                }
            }
            Step::NeedTan(challenge, resume) => {
                TAN_ASKED.store(true, Ordering::Relaxed);
                // Once per challenge, not again on every app poll.
                let repeat = challenge.rejected.is_some()
                    || matches!(challenge.kind, TanKind::Decoupled { polls_done, .. } if polls_done > 0);
                if let Some(check) = challenge.payee_check.as_ref().filter(|_| !repeat) {
                    eprintln!("\nPayee check of this order:");
                    show_vop(check);
                    registered_names(check, secrets);
                }
                match challenge.kind {
                    TanKind::Typed { .. } => {
                        if let Some(r) = &challenge.rejected {
                            eprintln!(
                                "\nThe bank rejected the TAN: {} {}",
                                r.code.code, r.code.text
                            );
                            if let Some(left) = r.attempts_left {
                                eprintln!("Attempts left: {left}");
                            }
                        }
                        eprintln!("\n{}", challenge.challenge);
                        let tan = ask_hidden("TAN: ");
                        dialog.submit_tan(resume, &tan).await?
                    }
                    TanKind::Decoupled {
                        auto_polling_allowed,
                        polls_done,
                        ..
                    } => {
                        if polls_done == 0 {
                            eprintln!("\nConfirm in your banking app: {}", challenge.challenge);
                        }
                        sleep_until(challenge.not_before).await;
                        if auto_polling_allowed == Some(false) || polls_done == 0 {
                            ask("Approved in the app? Press Enter to ask the bank: ");
                        }
                        dialog.poll(resume).await?
                    }
                }
            }
        };
    }
}

/// Whether `text` (a trace as JSON) holds `value`, as it is or as the
/// FinTS escape (`?` before `+ : ' ? @`) or XML escape (`&amp;` and the
/// like) would write it in a segment or a pain message. A value of digits
/// only (an account number) counts only where no digit touches it, so it
/// is not found inside a longer number such as the message size in HNHBK.
pub fn contains_value(text: &str, value: &str) -> bool {
    let fints: String = value
        .chars()
        .flat_map(|c| {
            let esc = matches!(c, '+' | ':' | '\'' | '?' | '@');
            esc.then_some('?').into_iter().chain([c])
        })
        .collect();
    let xml = value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;");
    let json = |v: &str| {
        serde_json::to_string(v).map_or_else(|_| v.to_string(), |j| j[1..j.len() - 1].to_string())
    };
    [value.to_string(), fints, xml]
        .iter()
        .flat_map(|v| [v.clone(), json(v)])
        .any(|v| found(text, &v))
}

fn found(text: &str, value: &str) -> bool {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return text.contains(value);
    }
    let bytes = text.as_bytes();
    text.match_indices(value).any(|(i, _)| {
        let before = i.checked_sub(1).map(|j| bytes[j]);
        let after = bytes.get(i + value.len()).copied();
        !before.is_some_and(|b| b.is_ascii_digit()) && !after.is_some_and(|b| b.is_ascii_digit())
    })
}
