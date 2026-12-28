//! Bounded telemetry ring buffer with sequence-gap detection.
//!
//! Industrial problem: a plant gateway buffers sensor frames before
//! forwarding them. Two silent killers: (1) unbounded buffering until
//! memory dies, (2) dropped frames nobody notices, so a chart shows a
//! smooth line over a gap where the machine actually tripped.
//!
//! Design:
//!  * Fixed capacity, no heap in the core: `Ring<T, N>` overwrites the
//!    oldest frame and *counts* every overwrite, never silently.
//!  * Every frame carries a sequence number; gaps (missing seq) and
//!    duplicates/out-of-order frames are counted as typed events.
//!  * Fixed-point milli-units for values: exact integer statistics,
//!    no float rounding in alarm math.
//!  * Checked arithmetic; bad input is a typed `Fault`, never a panic.
#![forbid(unsafe_code)]

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub value_milli: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Stored,
    StoredWithGap { missing: u64 },
    DuplicateOrLate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    ZeroCapacity,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::ZeroCapacity => write!(f, "ring capacity must be at least 1"),
        }
    }
}
impl std::error::Error for Fault {}

pub struct Ring<const N: usize> {
    buf: [Option<Frame>; N],
    head: usize, // next write position
    len: usize,
    last_seq: Option<u64>,
    pub overwritten: u64,
    pub missing_frames: u64,
    pub duplicate_frames: u64,
}

impl<const N: usize> Ring<N> {
    pub fn new() -> Result<Self, Fault> {
        if N == 0 {
            return Err(Fault::ZeroCapacity);
        }
        Ok(Self {
            buf: [None; N],
            head: 0,
            len: 0,
            last_seq: None,
            overwritten: 0,
            missing_frames: 0,
            duplicate_frames: 0,
        })
    }

    pub fn push(&mut self, frame: Frame) -> PushOutcome {
        let outcome = match self.last_seq {
            None => PushOutcome::Stored,
            Some(last) if frame.seq == last.wrapping_add(1) => PushOutcome::Stored,
            Some(last) if frame.seq > last.wrapping_add(1) => {
                let missing = frame.seq - last - 1;
                self.missing_frames = self.missing_frames.saturating_add(missing);
                PushOutcome::StoredWithGap { missing }
            }
            Some(_) => {
                self.duplicate_frames = self.duplicate_frames.saturating_add(1);
                return PushOutcome::DuplicateOrLate;
            }
        };
        if self.len == N {
            self.overwritten = self.overwritten.saturating_add(1);
        } else {
            self.len += 1;
        }
        self.buf[self.head] = Some(frame);
        self.head = (self.head + 1) % N;
        self.last_seq = Some(frame.seq);
        outcome
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Oldest-to-newest iteration without allocating.
    pub fn iter(&self) -> impl Iterator<Item = Frame> + '_ {
        let start = (self.head + N - self.len) % N;
        (0..self.len).map(move |i| {
            self.buf[(start + i) % N].expect("len tracks populated slots")
        })
    }

    /// (min, max, mean) in milli-units over buffered frames; None if empty.
    /// Mean uses i128 accumulation so a full ring cannot overflow.
    pub fn stats_milli(&self) -> Option<(i64, i64, i64)> {
        let mut it = self.iter();
        let first = it.next()?;
        let (mut min, mut max, mut sum) = (first.value_milli, first.value_milli, first.value_milli as i128);
        for f in it {
            min = min.min(f.value_milli);
            max = max.max(f.value_milli);
            sum += f.value_milli as i128;
        }
        Some((min, max, (sum / self.len as i128) as i64))
    }

    /// Data-quality verdict for the operator: any gap, duplicate or
    /// overwrite means the forwarded chart must be marked degraded.
    pub fn degraded(&self) -> bool {
        self.missing_frames > 0 || self.duplicate_frames > 0 || self.overwritten > 0
    }
}

fn main() {
    let mut ring = Ring::<4>::new().expect("capacity 4");
    for seq in [1u64, 2, 3, 7, 8] {
        let outcome = ring.push(Frame { seq, value_milli: seq as i64 * 1000 });
        println!("push seq={seq} -> {outcome:?}");
    }
    println!("buffered={} missing={} overwritten={} degraded={}",
             ring.len(), ring.missing_frames, ring.overwritten, ring.degraded());
    println!("stats (min,max,mean) milli = {:?}", ring.stats_milli());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u64) -> Frame {
        Frame { seq, value_milli: seq as i64 * 1000 }
    }

    #[test]
    fn wrap_overwrites_oldest_and_counts_it() {
        let mut ring = Ring::<3>::new().unwrap();
        for seq in 1..=5 {
            ring.push(frame(seq));
        }
        let seqs: Vec<u64> = ring.iter().map(|f| f.seq).collect();
        assert_eq!(seqs, vec![3, 4, 5]);
        assert_eq!(ring.overwritten, 2);
        assert!(ring.degraded());
    }

    #[test]
    fn gap_is_counted_not_hidden() {
        let mut ring = Ring::<8>::new().unwrap();
        ring.push(frame(10));
        assert_eq!(ring.push(frame(14)), PushOutcome::StoredWithGap { missing: 3 });
        assert_eq!(ring.missing_frames, 3);
    }

    #[test]
    fn duplicate_and_late_frames_rejected() {
        let mut ring = Ring::<8>::new().unwrap();
        ring.push(frame(5));
        assert_eq!(ring.push(frame(5)), PushOutcome::DuplicateOrLate);
        assert_eq!(ring.push(frame(3)), PushOutcome::DuplicateOrLate);
        assert_eq!(ring.len(), 1);
        assert_eq!(ring.duplicate_frames, 2);
    }

    #[test]
    fn stats_exact_in_milli_units() {
        let mut ring = Ring::<8>::new().unwrap();
        for (seq, v) in [(1, 1500), (2, 2500), (3, -500)] {
            ring.push(Frame { seq, value_milli: v });
        }
        assert_eq!(ring.stats_milli(), Some((-500, 2500, 1166)));
    }

    #[test]
    fn empty_ring_has_no_stats_and_is_not_degraded() {
        let ring = Ring::<4>::new().unwrap();
        assert!(ring.is_empty());
        assert_eq!(ring.stats_milli(), None);
        assert!(!ring.degraded());
    }

    #[test]
    fn zero_capacity_is_typed_fault() {
        assert_eq!(Ring::<0>::new().err(), Some(Fault::ZeroCapacity));
    }
}
