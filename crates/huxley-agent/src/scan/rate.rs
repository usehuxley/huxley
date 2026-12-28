//! The probe budget every method shares (ADR-158): at most `rate` probes a
//! second, evenly spaced, with no burst. Time comes from a [`Clock`], so
//! tests can step it.

use std::sync::Mutex;
use std::time::Duration;

/// Where the limiter gets the time: monotonic, from some start.
pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

/// The process's monotonic clock.
#[derive(Debug)]
pub struct SystemClock(std::time::Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// Probes go out one interval apart: whenever the last one went, the next
/// may go `1 / rate` seconds later, and time spent idle isn't saved up.
#[derive(Debug, Clone)]
pub struct Bucket {
    interval: Duration,
    next: Duration,
}

impl Bucket {
    /// A budget of `rate` probes a second (at least one).
    pub fn new(rate: u32) -> Self {
        // Rounded up, so `rate` intervals are never shorter than a second.
        Self {
            interval: Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(rate.max(1)))),
            next: Duration::ZERO,
        }
    }

    /// Takes a probe's turn at `now`, or says how long until there is one.
    ///
    /// # Errors
    /// The time to wait.
    pub fn take(&mut self, now: Duration) -> Result<(), Duration> {
        if now < self.next {
            return Err(self.next.saturating_sub(now));
        }
        self.next = now + self.interval;
        Ok(())
    }
}

/// A [`Bucket`] shared by every probe of a scan, counting what went out.
pub struct Limiter {
    bucket: Mutex<Bucket>,
    clock: Box<dyn Clock>,
    sent: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for Limiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limiter")
            .field("sent", &self.sent())
            .finish_non_exhaustive()
    }
}

impl Limiter {
    pub fn new(rate: u32, clock: Box<dyn Clock>) -> Self {
        Self {
            bucket: Mutex::new(Bucket::new(rate)),
            clock,
            sent: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Waits for a probe's turn.
    pub async fn take(&self) {
        loop {
            let now = self.clock.now();
            let wait = match self.bucket.lock() {
                Ok(mut b) => b.take(now),
                // A panicked holder: keep to the budget the slow way.
                Err(_) => Err(Duration::from_secs(1)),
            };
            match wait {
                Ok(()) => {
                    self.sent.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                Err(wait) => tokio::time::sleep(wait).await,
            }
        }
    }

    /// Probes sent so far.
    pub fn sent(&self) -> u64 {
        self.sent.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Under a clock stepped 100 µs at a time, with probes always waiting,
    /// no second ever holds more than `rate`, and most of the budget is
    /// used (each turn starts at the first step after the last one's
    /// interval, so a little is lost to the steps).
    #[test]
    fn no_second_holds_more_than_the_rate() {
        for rate in [1, 7, 25, 50, 333, 1000] {
            let mut bucket = Bucket::new(rate);
            let mut sent = Vec::new();
            let mut now = Duration::ZERO;
            while now < Duration::from_secs(10) {
                if bucket.take(now).is_ok() {
                    sent.push(now);
                }
                now += Duration::from_micros(100);
            }
            for (i, start) in sent.iter().enumerate() {
                let in_window = sent[i..]
                    .iter()
                    .take_while(|t| **t < *start + Duration::from_secs(1))
                    .count();
                assert!(
                    in_window <= rate as usize,
                    "{in_window} probes in a second at {rate}/s"
                );
            }
            assert!(
                sent.len() * 100 >= rate as usize * 10 * 90,
                "{rate}/s sent {}",
                sent.len()
            );
        }
    }

    /// Idle time isn't saved up into a burst.
    #[test]
    fn idle_time_doesnt_make_a_burst() {
        let mut bucket = Bucket::new(10);
        bucket.take(Duration::ZERO).unwrap();
        let later = Duration::from_secs(60);
        bucket.take(later).unwrap();
        assert_eq!(bucket.take(later).unwrap_err(), Duration::from_millis(100));
    }

    struct Fixed(std::sync::Arc<std::sync::Mutex<Duration>>);

    impl Clock for Fixed {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }

    /// The limiter waits out its turn, and counts.
    #[tokio::test]
    async fn the_limiter_waits_its_turn() {
        let time = std::sync::Arc::new(std::sync::Mutex::new(Duration::ZERO));
        let limiter = std::sync::Arc::new(Limiter::new(20, Box::new(Fixed(time.clone()))));
        limiter.take().await;
        let waiting = {
            let limiter = limiter.clone();
            tokio::spawn(async move { limiter.take().await })
        };
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!waiting.is_finished(), "a second probe in the same 50 ms");
        *time.lock().unwrap() = Duration::from_millis(50);
        tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(limiter.sent(), 2);
    }
}
