use crate::diagnostics::Reason;
use std::time::{Duration, Instant};
use typeclaw_core::edit::{READBACK_TIMEOUT_MS, readback_delay_ms};

// Only an explicitly verified previous state returns None. Unknown ranges,
// different text and focus changes fail immediately. Never pass a write here.
pub fn wait<T>(
    timeout: Reason,
    mut read: impl FnMut() -> Result<Option<T>, Reason>,
    mut sleep: impl FnMut(Duration),
) -> Result<T, Reason> {
    let deadline = Instant::now() + Duration::from_millis(READBACK_TIMEOUT_MS.into());
    let mut attempt = 0;
    loop {
        if Instant::now() >= deadline {
            return Err(timeout);
        }
        let observed = read()?;
        if Instant::now() >= deadline {
            return Err(timeout);
        }
        if let Some(result) = observed {
            return Ok(result);
        }
        let delay = readback_delay_ms(attempt);
        if delay == 0 {
            return Err(timeout);
        }
        sleep(Duration::from_millis(delay.into()));
        attempt += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_provider_repeats_reads_only() {
        let mut observations = [None, None, Some(4)].into_iter();
        let mut delays = Vec::new();
        let result = wait(
            Reason::EditFailed(0),
            || observations.next().ok_or(Reason::NoRange),
            |d| delays.push(d.as_millis()),
        );
        assert_eq!(result, Ok(4));
        assert_eq!(delays, [1, 2]);
    }

    #[test]
    fn never_accept_a_later_match_after_losing_the_field_or_range() {
        for error in [
            Reason::FocusChanged,
            Reason::StaleRequest,
            Reason::Protected,
            Reason::NoRange,
        ] {
            let mut steps = [Ok(None), Err(error), Ok(Some(()))].into_iter();
            assert_eq!(
                wait(
                    Reason::EditFailed(0),
                    || steps.next().ok_or(Reason::EditFailed(0))?,
                    |_| {}
                ),
                Err(error)
            );
            assert_eq!(steps.len(), 1);
        }
    }

    #[test]
    fn unchanged_provider_times_out() {
        let mut reads = 0;
        let result = wait(
            Reason::EditFailed(0),
            || {
                reads += 1;
                Ok(None::<()>)
            },
            |_| {},
        );
        assert_eq!(result, Err(Reason::EditFailed(0)));
        assert_eq!(reads, 7);
    }
}
