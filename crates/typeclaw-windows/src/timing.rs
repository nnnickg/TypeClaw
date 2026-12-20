// Opt-in histograms only. No per-event records, identities or timestamps.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[cfg(windows)]
use std::{io::Write, sync::OnceLock, time::Instant};

pub struct Histogram {
    step_us: u64,
    bins: [AtomicU64; 1001],
    max: AtomicU64,
}

impl Histogram {
    const fn new(step_us: u64) -> Self {
        Self {
            step_us,
            bins: [const { AtomicU64::new(0) }; 1001],
            max: AtomicU64::new(0),
        }
    }
    fn record(&self, us: u64) {
        self.bins[(us / self.step_us).min(1000) as usize].fetch_add(1, Relaxed);
        self.max.fetch_max(us, Relaxed);
    }
    fn report(&self, label: &str) -> String {
        let bins = self.bins.each_ref().map(|n| n.load(Relaxed));
        let count: u64 = bins.iter().sum();
        let max = self.max.load(Relaxed);
        let percentile = |rank| {
            let mut total = 0;
            for (index, n) in bins.iter().take(1000).enumerate() {
                total += n;
                if total * 100 >= count * rank {
                    return max.min((index as u64 + 1) * self.step_us - 1);
                }
            }
            max
        };
        format!(
            "{label} count={count} p50_upper_us={} p95_upper_us={} max_us={max} overflow={}",
            percentile(50),
            percentile(95),
            bins[1000]
        )
    }
}

#[cfg(windows)]
pub struct Timings {
    pub hook: Histogram,
    pub physical_down: Histogram,
    pub replaced: Histogram,
    pub corrected: Histogram,
    pub failed: Histogram,
    pub rejected: Histogram,
    pub dropped: AtomicU64,
}

#[cfg(windows)]
pub static METRICS: OnceLock<Timings> = OnceLock::new();

#[cfg(windows)]
impl Histogram {
    pub fn elapsed(&self, start: Instant) {
        self.record_sample(start, None);
    }

    pub fn record_sample(&self, start: Instant, subset: Option<&Self>) {
        let us = start.elapsed().as_nanos().div_ceil(1000) as u64;
        self.record(us);
        if let Some(histogram) = subset {
            histogram.record(us);
        }
    }
}

#[cfg(windows)]
pub fn init() -> std::io::Result<Option<std::fs::File>> {
    let Some(path) = std::env::var_os("TYPECLAW_TIMINGS").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let file = std::fs::File::create_new(path)?;
    let _ = METRICS.set(Timings {
        hook: Histogram::new(1),
        physical_down: Histogram::new(1),
        replaced: Histogram::new(100),
        corrected: Histogram::new(1000),
        failed: Histogram::new(1000),
        rejected: Histogram::new(1000),
        dropped: AtomicU64::new(0),
    });
    Ok(Some(file))
}

#[cfg(windows)]
pub fn finish(file: Option<std::fs::File>) -> std::io::Result<()> {
    if let (Some(mut f), Some(t)) = (file, METRICS.get()) {
        for (name, histogram) in [
            ("hook", &t.hook),
            ("physical_down", &t.physical_down),
            ("replacement", &t.replaced),
            ("confirmed", &t.corrected),
            ("failed_attempts", &t.failed),
            ("rejected_or_stale", &t.rejected),
        ] {
            writeln!(f, "{}", histogram.report(name))?;
        }
        writeln!(f, "queue_drops={}", t.dropped.load(Relaxed))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn quick_injected_events_do_not_dilute_physical_waits() {
        let all = Histogram::new(1);
        let physical = Histogram::new(1);
        for _ in 0..100 {
            all.record_sample(Instant::now(), None);
        }
        all.record_sample(
            Instant::now() - std::time::Duration::from_millis(3),
            Some(&physical),
        );
        assert!(physical.report("physical_down").contains("count=1 "));
        assert!(physical.max.load(Relaxed) >= 3000);
        assert!(all.report("hook").contains("count=101 "));
    }

    #[test]
    fn keeps_slow_tail_and_outliers() {
        let h = Histogram::new(1);
        for _ in 0..95 {
            h.record(90);
        }
        for _ in 0..5 {
            h.record(2400);
        }
        assert_eq!(
            h.report("hook"),
            "hook count=100 p50_upper_us=90 p95_upper_us=90 max_us=2400 overflow=5"
        );
        h.record(1500);
        assert!(h.report("hook").contains("p95_upper_us=2400"));
    }
}
