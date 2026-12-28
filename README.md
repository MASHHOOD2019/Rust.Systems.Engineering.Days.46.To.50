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

## Day 50: Telemetry Ring Buffer With Gap Detection (Rust)

[`day-50-telemetry-ring/`](day-50-telemetry-ring/) - a plant gateway
buffering sensor frames has two silent killers: unbounded buffering until
memory dies, and dropped frames nobody notices, so the chart draws a smooth
line over the gap where the machine tripped. This fixed-capacity ring
(no heap in the core, `#![forbid(unsafe_code)]`) overwrites the oldest
frame and *counts* every overwrite; sequence numbers make gaps and
duplicate/late frames typed, counted events; statistics are exact
fixed-point milli-units with i128 accumulation; and a `degraded()` verdict
tells the operator the forwarded data must be marked as such.

6 unit tests pass; `cargo clippy --all-targets -- -D warnings` clean.

![Day 50 actual test output](docs/screenshots/day-50-output.svg)

```bash
cd day-50-telemetry-ring
rustc --edition 2021 -O src/main.rs -o ring && ./ring
rustc --edition 2021 --test src/main.rs -o ring_test && ./ring_test
```

## Contributors

- **Mashhood Ali** ([@MASHHOOD2019](https://github.com/MASHHOOD2019)) - author and maintainer.

## License

MIT. See [LICENSE](LICENSE).
