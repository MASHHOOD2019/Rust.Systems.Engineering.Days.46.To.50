# Rust Systems Engineering, Days 46 to 50

Memory-safe systems programs for safety-critical and industrial use.
Every program in this block forbids `unsafe`, treats bad input as a typed
fault instead of a panic, and ships with unit tests.

## Day 48: Safety-Critical Plant Sensor Monitor

A sensor monitor built the way plant protection logic is built: silence,
frozen readings and clock problems are faults, never "all normal".

- **No heap allocation in the core**: samples live in a fixed-capacity
  ring buffer, so behaviour is deterministic on a server or a small
  controller.
- **Fixed-point milli-units**: alarm comparisons are exact integers, float
  rounding never decides a trip.
- **Hysteresis alarm**: separate trip and clear thresholds stop output
  flapping at the limit.
- **Stuck-sensor detection**: an identical raw value repeated too many
  times is a frozen transmitter fault, not a stable process.
- **Watchdog fail-safe**: no data before the deadline forces an explicit
  fail-safe state.
- **Checked arithmetic** throughout, and `#![forbid(unsafe_code)]`.

### Run

```bash
rustc --edition 2021 -O src/main.rs -o monitor && ./monitor
rustc --edition 2021 --test src/main.rs -o monitor_test && ./monitor_test
```

No external crates. 6 unit tests cover hysteresis, stuck sensor, watchdog,
clock regression, config validation and ring-buffer wrap.

![Day 48 test output](docs/screenshots/day-48-output.svg)

## Direction

This block serves one goal: safe systems software for industries and
safety-critical environments, where the monitor must fail loudly and
safely instead of quietly and wrongly.
