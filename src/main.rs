//! Safety-critical plant sensor monitor.
//!
//! Design notes
//! ------------
//! - The core never allocates: samples live in a fixed-capacity ring buffer
//!   on the stack, so behaviour is identical on a server and on a small
//!   controller with no heap. Deterministic memory is a safety property.
//! - Every failure is a typed `Fault`, never a panic. A monitor that crashes
//!   on bad input is worse than the fault it was watching for.
//! - Alarm trips use hysteresis (separate trip and clear thresholds) so a
//!   reading hovering at the limit cannot flap the alarm output.
//! - A stuck sensor (identical raw value for N consecutive samples) is a
//!   fault, not "stable process": in a real plant a frozen transmitter is
//!   a classic hidden failure.
//! - A watchdog deadline turns "no data" into an explicit fail-safe state.
//!   Silence from a sensor must never be interpreted as "all normal".
//! - Arithmetic is checked or saturating throughout; overflow wraps are
//!   treated as bugs, not behaviour.

#![forbid(unsafe_code)]

/// One raw sensor sample. Values are fixed-point milli-units (value * 1000)
/// so comparisons are exact and float rounding never decides an alarm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub at_ms: u64,
    pub milli_value: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Reading above the trip threshold.
    OverLimit { milli_value: i64 },
    /// Same raw value repeated too many times: transmitter likely frozen.
    StuckSensor { repeats: u32 },
    /// No sample arrived before the watchdog deadline.
    WatchdogExpired { silent_ms: u64 },
    /// Timestamp went backwards; clock or stream is untrustworthy.
    ClockRegression { last_ms: u64, got_ms: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Normal,
    Tripped,
    FailSafe,
}

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub trip_above_milli: i64,
    pub clear_below_milli: i64,
    pub stuck_repeats: u32,
    pub watchdog_ms: u64,
}

const CAPACITY: usize = 64;

/// Fixed-capacity ring buffer. Push is O(1), never allocates, and the
/// oldest sample is overwritten once full.
pub struct RingBuffer {
    buf: [Sample; CAPACITY],
    head: usize,
    len: usize,
}

impl RingBuffer {
    pub fn new() -> Self {
        Self {
            buf: [Sample { at_ms: 0, milli_value: 0 }; CAPACITY],
            head: 0,
            len: 0,
        }
    }

    pub fn push(&mut self, sample: Sample) {
        self.buf[self.head] = sample;
        self.head = (self.head + 1) % CAPACITY;
        if self.len < CAPACITY {
            self.len += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Exact integer mean of buffered milli-values, or None when empty.
    pub fn mean_milli(&self) -> Option<i64> {
        if self.len == 0 {
            return None;
        }
        let mut sum: i128 = 0;
        for i in 0..self.len {
            sum += self.buf[i].milli_value as i128;
        }
        Some((sum / self.len as i128) as i64)
    }
}

impl Default for RingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Monitor {
    cfg: Config,
    state: State,
    history: RingBuffer,
    last: Option<Sample>,
    repeat_count: u32,
    trip_count: u64,
}

impl Monitor {
    pub fn new(cfg: Config) -> Result<Self, &'static str> {
        if cfg.clear_below_milli >= cfg.trip_above_milli {
            return Err("clear threshold must be below trip threshold");
        }
        if cfg.stuck_repeats == 0 {
            return Err("stuck_repeats must be at least 1");
        }
        if cfg.watchdog_ms == 0 {
            return Err("watchdog must be at least 1 ms");
        }
        Ok(Self {
            cfg,
            state: State::Normal,
            history: RingBuffer::new(),
            last: None,
            repeat_count: 0,
            trip_count: 0,
        })
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn trip_count(&self) -> u64 {
        self.trip_count
    }

    pub fn buffered(&self) -> usize {
        self.history.len()
    }

    pub fn mean_milli(&self) -> Option<i64> {
        self.history.mean_milli()
    }

    /// Feed one sample. Returns the fault that changed state, if any.
    pub fn on_sample(&mut self, sample: Sample) -> Option<Fault> {
        if let Some(prev) = self.last {
            if sample.at_ms < prev.at_ms {
                self.state = State::FailSafe;
                return Some(Fault::ClockRegression {
                    last_ms: prev.at_ms,
                    got_ms: sample.at_ms,
                });
            }
            if sample.milli_value == prev.milli_value {
                self.repeat_count = self.repeat_count.saturating_add(1);
            } else {
                self.repeat_count = 0;
            }
        }
        self.last = Some(sample);
        self.history.push(sample);

        if self.repeat_count >= self.cfg.stuck_repeats {
            self.state = State::FailSafe;
            return Some(Fault::StuckSensor {
                repeats: self.repeat_count,
            });
        }

        match self.state {
            State::Normal if sample.milli_value > self.cfg.trip_above_milli => {
                self.state = State::Tripped;
                self.trip_count = self.trip_count.saturating_add(1);
                Some(Fault::OverLimit {
                    milli_value: sample.milli_value,
                })
            }
            State::Tripped if sample.milli_value < self.cfg.clear_below_milli => {
                self.state = State::Normal;
                None
            }
            _ => None,
        }
    }

    /// Call periodically. Silence past the deadline forces fail-safe.
    pub fn on_tick(&mut self, now_ms: u64) -> Option<Fault> {
        if let Some(prev) = self.last {
            let silent = now_ms.saturating_sub(prev.at_ms);
            if silent > self.cfg.watchdog_ms && self.state != State::FailSafe {
                self.state = State::FailSafe;
                return Some(Fault::WatchdogExpired { silent_ms: silent });
            }
        }
        None
    }
}

fn main() {
    let cfg = Config {
        trip_above_milli: 100_000, // 100.000 units
        clear_below_milli: 95_000,
        stuck_repeats: 5,
        watchdog_ms: 2_000,
    };
    let mut mon = Monitor::new(cfg).expect("valid config");
    let stream = [
        (0, 80_000),
        (500, 92_000),
        (1_000, 101_500), // trips
        (1_500, 97_000),  // dead band: stays tripped
        (2_000, 94_000),  // clears
        (2_500, 94_000),
    ];
    for (at_ms, milli_value) in stream {
        let fault = mon.on_sample(Sample { at_ms, milli_value });
        println!(
            "t={at_ms:>5}ms value={:.3} state={:?} fault={fault:?}",
            milli_value as f64 / 1000.0,
            mon.state()
        );
    }
    let fault = mon.on_tick(9_000);
    println!("watchdog tick fault={fault:?} state={:?}", mon.state());
    println!(
        "trips={} buffered={} mean_milli={:?}",
        mon.trip_count(),
        mon.buffered(),
        mon.mean_milli()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config {
            trip_above_milli: 100_000,
            clear_below_milli: 95_000,
            stuck_repeats: 3,
            watchdog_ms: 2_000,
        }
    }

    fn s(at_ms: u64, milli_value: i64) -> Sample {
        Sample { at_ms, milli_value }
    }

    #[test]
    fn hysteresis_holds_inside_dead_band() {
        let mut m = Monitor::new(cfg()).unwrap();
        assert_eq!(m.on_sample(s(0, 99_000)), None);
        assert!(matches!(m.on_sample(s(1, 101_000)), Some(Fault::OverLimit { .. })));
        assert_eq!(m.state(), State::Tripped);
        assert_eq!(m.on_sample(s(2, 97_000)), None);
        assert_eq!(m.state(), State::Tripped);
        assert_eq!(m.on_sample(s(3, 94_000)), None);
        assert_eq!(m.state(), State::Normal);
        assert_eq!(m.trip_count(), 1);
    }

    #[test]
    fn stuck_sensor_is_a_fault_not_stability() {
        let mut m = Monitor::new(cfg()).unwrap();
        for t in 0..3 {
            assert_eq!(m.on_sample(s(t, 50_000)), None);
        }
        assert!(matches!(
            m.on_sample(s(3, 50_000)),
            Some(Fault::StuckSensor { .. })
        ));
        assert_eq!(m.state(), State::FailSafe);
    }

    #[test]
    fn watchdog_turns_silence_into_fail_safe() {
        let mut m = Monitor::new(cfg()).unwrap();
        m.on_sample(s(1_000, 10_000));
        assert_eq!(m.on_tick(2_500), None);
        assert!(matches!(
            m.on_tick(3_500),
            Some(Fault::WatchdogExpired { silent_ms: 2_500 })
        ));
        assert_eq!(m.state(), State::FailSafe);
    }

    #[test]
    fn clock_regression_fails_safe() {
        let mut m = Monitor::new(cfg()).unwrap();
        m.on_sample(s(1_000, 10_000));
        assert!(matches!(
            m.on_sample(s(900, 11_000)),
            Some(Fault::ClockRegression { .. })
        ));
        assert_eq!(m.state(), State::FailSafe);
    }

    #[test]
    fn invalid_config_is_rejected() {
        let mut bad = cfg();
        bad.clear_below_milli = bad.trip_above_milli;
        assert!(Monitor::new(bad).is_err());
    }

    #[test]
    fn ring_buffer_wraps_and_mean_stays_exact() {
        let mut rb = RingBuffer::new();
        for i in 0..(CAPACITY as u64 + 10) {
            rb.push(s(i, 1_000));
        }
        assert_eq!(rb.len(), CAPACITY);
        assert_eq!(rb.mean_milli(), Some(1_000));
    }
}
