//! Synchronous driver for the same transaction that Swift drives asynchronously.
//! A provider may need several observations to prove one edit. They all charge
//! the same deadline, including nested focus and caret checks.
use super::Reason;
use std::time::{Duration, Instant};
use typeclaw_core::transaction::{Observation, Operation, Transaction};

pub(super) struct Flow {
    transaction: Transaction,
    write_dispatched: bool,
}

impl Flow {
    pub fn new(selection: bool) -> Self {
        Self {
            transaction: Transaction::new(selection),
            write_dispatched: false,
        }
    }

    pub fn operation(&self) -> Operation {
        self.transaction.operation()
    }

    pub fn write_dispatched(&self) -> bool {
        self.write_dispatched
    }

    pub fn dispatch(&mut self, op: Operation) -> Result<(), Reason> {
        if self.transaction.dispatch(op) {
            self.write_dispatched |= op == Operation::Write;
            Ok(())
        } else {
            Err(Reason::StaleRequest)
        }
    }

    // A stale batch is rejected by the hook before the first event.
    // A transport error, in contrast, may have delivered input.
    pub fn batch<T>(&mut self, post: impl FnOnce() -> Result<T, Reason>) -> Result<T, Reason> {
        self.dispatch(Operation::Write)?;
        let result = post();
        if matches!(result, Err(Reason::StaleRequest)) {
            self.write_dispatched = false;
        }
        result
    }

    // Require the specific next command. An incomplete write can never
    // transition directly to layout selection.
    pub fn confirmed(&mut self, next: Operation) -> Result<(), Reason> {
        let _ = self
            .transaction
            .observe(Observation::Confirmed, next == Operation::Restore, 0);
        if self.operation() == next {
            Ok(())
        } else {
            Err(Reason::EditFailed(0))
        }
    }

    pub fn poll<T>(
        &mut self,
        timeout: Reason,
        mut read: impl FnMut(&mut Self) -> Result<Option<T>, Reason>,
        mut sleep: impl FnMut(Duration),
    ) -> Result<T, Reason> {
        loop {
            if !self.transaction.active() {
                return Err(timeout);
            }
            let start = Instant::now();
            let value = read(self)?;
            if !self.transaction.active() {
                return Err(timeout);
            }
            if let Some(value) = value {
                return Ok(value);
            }
            let delay = self
                .transaction
                .observe(
                    Observation::Pending,
                    false,
                    start.elapsed().as_millis() as u32,
                )
                .ok_or(timeout)?;
            if delay != 0 {
                sleep(Duration::from_millis(delay.into()));
            }
        }
    }

    pub fn end(&mut self, reason: Reason) {
        if matches!(
            reason,
            Reason::StaleRequest
                | Reason::FocusChanged
                | Reason::WindowChanged
                | Reason::ElementChanged
        ) {
            self.transaction.cancel();
        } else {
            let _ = self.transaction.observe(Observation::Invalid, false, 0);
        }
    }
}

#[test]
fn shared_edit_contract() -> Result<(), Box<dyn std::error::Error>> {
    use Operation::*;
    let cases = include_str!("../../../../docs/edit-contract.tsv");
    let mut tested = 0;
    for row in cases.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<_> = row.split('\t').collect();
        assert_eq!(fields.len(), 7);
        let mut flow = Flow::new(true);
        let mut counts = [0usize; 3];
        let result = (|| -> Result<(), Reason> {
            for (i, op) in [Select, Write, Restore].into_iter().enumerate() {
                flow.dispatch(op)?;
                if i > 0 {
                    counts[i - 1] += 1;
                }
                let mut reads = fields[i + 1].bytes();
                flow.poll(
                    Reason::EditFailed(0),
                    |_| match reads.next() {
                        Some(b'c') => Ok(Some(())),
                        Some(b'p') => Ok(None),
                        _ => Err(Reason::StaleRequest),
                    },
                    |_| {},
                )?;
                let next = match op {
                    Select => Write,
                    Write if fields[3] != "-" => Restore,
                    _ => Verified,
                };
                flow.confirmed(next)?;
                if next == Verified {
                    counts[2] += 1;
                    break;
                }
            }
            Ok(())
        })();
        if let Err(reason) = result {
            flow.end(reason);
        }
        assert_eq!(
            counts,
            [fields[4].parse()?, fields[5].parse()?, fields[6].parse()?],
            "{}",
            fields[0]
        );
        assert_eq!(flow.write_dispatched(), counts[0] == 1);
        assert_eq!(flow.operation() == Verified, counts[2] == 1);
        tested += 1;
    }
    assert!(tested > 0);
    Ok(())
}

#[test]
fn only_rejected_batches_can_resume_the_original_word() {
    for (reason, dispatched) in [(Reason::StaleRequest, false), (Reason::EditFailed(0), true)] {
        let mut flow = Flow::new(false);
        assert_eq!(flow.batch(|| Err::<(), _>(reason)), Err(reason));
        flow.end(reason);
        assert_eq!(flow.write_dispatched(), dispatched);
    }
}
