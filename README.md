# ferrite-nucleo-l4a6zg-rtic

RTIC v1 example firmware demonstrating the [ferrite-sdk](https://github.com/mighty840/ferrite-sdk)
on an STM32 Nucleo-L4A6ZG (Nucleo-144) board.

This example uses RTIC v1 (`cortex-m-rtic` 1.1) for priority-based cooperative task scheduling
with `systick-monotonic` for periodic task spawning. It provisions a device key, collects metrics
(`loop_count`, `uptime_seconds`), encodes heartbeat and metric chunks, and streams them over RTT
to the host. A Python bridge script forwards the chunks to the ferrite-server for display on the
dashboard.

## Hardware

| Item | Value |
|------|-------|
| Board | [NUCLEO-L4A6ZG](https://www.st.com/en/evaluation-tools/nucleo-l4a6zg.html) |
| MCU | STM32L4A6ZGTx -- Cortex-M4F, 1 MB Flash, 320 KB RAM |
| Target | `thumbv7em-none-eabihf` |
| Debug probe | Onboard ST-LINK/V2.1 |
| LD1 (green, PC7) | Toggled at 1 Hz by heartbeat task |
| LD2 (blue, PB7) | Triple flash on boot; blinks during chunk encoding |

## Prerequisites

```bash
# Rust embedded toolchain
rustup target add thumbv7em-none-eabihf

# probe-rs for flashing and RTT
cargo install probe-rs-tools

# Python bridge dependencies
pip install requests
```

**USB permissions (Linux):** If `probe-rs` fails with "Permission denied", add udev
rules for ST-LINK:

```bash
# /etc/udev/rules.d/69-probe-rs.rules
SUBSYSTEM=="usb", ATTR{idVendor}=="0483", ATTR{idProduct}=="374b", MODE="0666"
```

Then reload: `sudo udevadm control --reload-rules && sudo udevadm trigger`

## Quick start

```bash
# 1. Clone (ferrite-sdk must be at ../iotai_sdk/ferrite-sdk)
git clone https://github.com/mighty840/ferrite-nucleo-l4a6zg-rtic.git
cd ferrite-nucleo-l4a6zg-rtic

# 2. Build
cargo build --release

# 3. Flash and run (shows defmt logs via RTT)
cargo run --release

# 4. In another terminal, start ferrite-server
cd ../iotai_sdk && cargo run -p ferrite-server

# 5. Run the RTT bridge to forward chunks to the server
python3 rtt_bridge.py
```

## Project layout

```
src/main.rs            RTIC v1 firmware (no_std, cortex-m-rtic 1.1)
memory.x               Linker script: Flash, RAM, and retained-RAM regions
build.rs               Copies memory.x to OUT_DIR, generates FERRITE_BUILD_ID
rtt_bridge.py          Host-side script: RTT capture -> HTTP POST to ferrite-server
.cargo/config.toml     Build target, probe-rs runner, defmt linker flags
```

## How it works

### RTIC v1 architecture

This firmware is structured as an RTIC v1 application with three main components:

- **`#[init]`** -- Runs once at startup. Configures GPIO (raw PAC for PB7 and PC7),
  enables the DWT cycle counter, initializes ferrite-sdk, provisions a device key,
  creates the SysTick monotonic, and schedules the initial task spawns.

- **`#[idle]`** -- Runs when no tasks are pending. Executes WFI (Wait For Interrupt)
  to save power.

- **`heartbeat` task** -- Software task dispatched every 1 second. Toggles the green
  LED, increments metrics, encodes a heartbeat chunk, and logs it via defmt RTT.

- **`metrics_report` task** -- Software task dispatched every 5 seconds. Encodes all
  current metric values as metric chunks and logs them via defmt RTT.

### SysTick monotonic

The SysTick timer is configured as a 1000 Hz monotonic (1 ms resolution) using
`systick-monotonic`. This provides `spawn_after()` and `spawn_at()` for periodic
task scheduling. The monotonic is initialized with the MSI default clock of 4 MHz.

### DWT cycle counter for SDK ticks

The ferrite-sdk `ticks_fn` uses the DWT cycle counter (`DWT::cycle_count()`) rather
than the SysTick monotonic. This avoids the complexity of accessing RTIC monotonics
from within the SDK's tick function. The DWT counter runs at the CPU clock frequency
(4 MHz default).

### Task dispatching

RTIC v1 uses hardware interrupts for software task dispatching. This example uses
the SPI1 interrupt (which is not connected to any peripheral) as the dispatcher.
Both `heartbeat` and `metrics_report` are software tasks at the default priority (1).

## RTIC v1 vs v2

This example uses **RTIC v1** (`cortex-m-rtic = "1.1"`), not RTIC v2 (`rtic = "2.x"`).
Key differences:

| Feature | RTIC v1 (this example) | RTIC v2 |
|---------|------------------------|---------|
| Crate | `cortex-m-rtic` | `rtic` |
| Tasks | Synchronous functions | `async` functions |
| Monotonic | `#[monotonic]` attribute | `rtic-monotonics` crate |
| Init return | `(Shared, Local, init::Monotonics)` | `(Shared, Local)` |
| App attribute | `#[rtic::app(device = ..., dispatchers = [...])]` | Same |
| Timing | `spawn_after()` / `spawn_at()` | `.await` with async monotonics |

## Registering the device on the server

Before the dashboard shows the device by name, register it:

```bash
curl -u admin:admin -X POST http://localhost:4000/devices/register \
  -H "Content-Type: application/json" \
  -d '{"device_key": "A3B15569", "name": "Nucleo-L4A6ZG-RTIC", "tags": "stm32,nucleo,rtic"}'
```

The device key is logged at boot (`boot ok, device_key=a3b15569`). Once registered,
incoming heartbeats with that key automatically set the device status to "online".

## RTT bridge usage

```bash
# Default: localhost:4000, admin/admin auth
python3 rtt_bridge.py

# Custom server
python3 rtt_bridge.py --server http://192.168.1.100:4000

# Custom auth
python3 rtt_bridge.py --user myuser --password mypass
```

The bridge flashes the firmware, captures RTT output, and forwards chunks in real time.
Press Ctrl+C to stop.

## Known issues and pitfalls

### RTIC v1 dispatcher interrupt

RTIC v1 requires a free (unused) hardware interrupt for each software task priority
level. This example uses `SPI1` as the dispatcher interrupt. If you use SPI1 in your
application, change the dispatcher to another unused interrupt (e.g., `SPI2`, `SPI3`).

### SysTick is claimed by the monotonic

The SysTick timer is exclusively used by `systick-monotonic`. It cannot be used for
`cortex_m::asm::delay()` or any other purpose once RTIC starts. The boot-time LED
flashing uses `cortex_m::asm::delay()` which busy-loops on the CPU cycle counter
and works fine before the monotonic is initialized.

### DWT cycle counter wraps

The DWT cycle counter is 32 bits and wraps at 2^32 cycles. At the default 4 MHz MSI
clock, this is approximately 1073 seconds (~18 minutes). This is acceptable for metric
timestamps but not suitable for long-running absolute time tracking.

### UploadManager stack overflow

The SDK's `UploadManager::upload_async()` allocates ~8 KB on the stack
(`heapless::Vec<heapless::Vec<u8, 256>, 32>`). This overflows the default Cortex-M
stack. The firmware works around this by calling `state.encoder.encode_heartbeat()`
directly with a single `[u8; 256]` buffer.

### memory.x and retained RAM

The custom `memory.x` linker script reserves the top 1 KB of SRAM (0x2004FC00-0x2004FFFF)
as a `RETAINED` section for ferrite-sdk's retained RAM (device key, boot sequence, etc.).
The main RAM region is reduced to 319 KB accordingly. Do not enable any HAL or PAC
`memory-x` feature, as it would conflict with this custom linker script.

### stm32l4 PAC version

The `stm32l4` PAC must be version 0.15 with the `stm32l4x6` feature (note: the PAC
uses family-level features like `stm32l4x6`, not chip-specific ones like `stm32l4a6`).
The `rt` feature is required for RTIC's interrupt vector table integration. The device
path in the RTIC app attribute is `stm32l4::stm32l4x6`. Using a different PAC version
or chip feature will cause compilation errors.

### defmt version mismatch

`defmt 0.3.100` is a shim for `defmt 1.0`. Newer versions of `probe-rs` may fail to
parse the defmt section format. If you see defmt decoding errors, pin `defmt = "=0.3.10"`
in Cargo.toml.

## License

Same license as ferrite-sdk.
