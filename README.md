# ferrite-nucleo-l4a6zg-rtic

RTIC v1 example firmware demonstrating the [ferrite-sdk](https://github.com/mighty840/ferrite-sdk)
on an STM32 Nucleo-L4A6ZG (Nucleo-144) board.

This example uses RTIC v1 (`cortex-m-rtic` 1.1) with a TIM2 hardware interrupt for 1 Hz periodic
heartbeat and metric collection. It provisions a device key, collects metrics (`loop_count`,
`uptime_seconds`), encodes heartbeat and metric chunks, and streams them over RTT to the host.
A Python bridge script forwards the chunks to the ferrite-server for display on the dashboard.

## Hardware

| Item | Value |
|------|-------|
| Board | [NUCLEO-L4A6ZG](https://www.st.com/en/evaluation-tools/nucleo-l4a6zg.html) |
| MCU | STM32L4A6ZGTx -- Cortex-M4F, 1 MB Flash, 320 KB RAM |
| Target | `thumbv7em-none-eabihf` |
| Debug probe | Onboard ST-LINK/V2.1 |
| LD1 (green, PC7) | Toggled at 1 Hz by TIM2 interrupt |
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

# 3. Flash and reset (do NOT use `cargo run` — see Known Issues)
probe-rs download --chip STM32L4A6ZGTx target/thumbv7em-none-eabihf/release/ferrite-nucleo-l4a6zg-rtic
probe-rs reset --chip STM32L4A6ZGTx

# 4. Attach for RTT output (in same terminal)
probe-rs attach --chip STM32L4A6ZGTx target/thumbv7em-none-eabihf/release/ferrite-nucleo-l4a6zg-rtic

# 5. In another terminal, start ferrite-server
cd ../iotai_sdk && cargo run -p ferrite-server

# 6. Run the RTT bridge to forward chunks to the server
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

This firmware is structured as an RTIC v1 application with two main components:

- **`#[init]`** -- Runs once at startup. Configures GPIO (raw PAC for PB7 and PC7),
  enables TIM2 at 1 Hz, initializes ferrite-sdk, and provisions a device key.

- **`#[idle]`** -- Runs when no interrupts are pending. Executes WFI (Wait For Interrupt)
  to save power.

- **`tick` task** -- Hardware task bound to `TIM2`. Fires at 1 Hz. Toggles the green
  LED, increments metrics, encodes heartbeat chunks, and encodes metric chunks every
  5 seconds. All chunk data is logged via defmt RTT.

### TIM2 hardware timer

TIM2 is configured with PSC=3999 and ARR=999 at the 4 MHz MSI default clock, producing
a 1 Hz update interrupt. This is simpler and more reliable than using `systick-monotonic`
software task scheduling on this board.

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

The bridge flashes the firmware, attaches for RTT capture, and forwards chunks in real time.
Press Ctrl+C to stop.

## Known issues and pitfalls

### probe-rs run causes boot loops

`probe-rs run` causes repeated resets on this board due to RTT re-attachment behavior.
**Always use `probe-rs download` + `probe-rs reset` + `probe-rs attach`** instead.
The `rtt_bridge.py` script handles this automatically.

### UploadManager stack overflow

The SDK's `UploadManager::upload_async()` allocates ~8 KB on the stack
(`heapless::Vec<heapless::Vec<u8, 256>, 32>`). This overflows the default Cortex-M
stack. The firmware works around this by calling `state.encoder.encode_heartbeat()`
directly with a single `[u8; 256]` buffer.

### VCP serial port

The Nucleo-L4A6ZG's ST-LINK VCP is wired to LPUART1 (PG7 TX / PG8 RX). Some board
revisions have unpopulated solder bridges that prevent VCP data from reaching the host.
The RTT-based bridge avoids this entirely by using the debug probe (SWD) for data
transport instead of serial.

### memory.x and retained RAM

The custom `memory.x` linker script reserves the top 1 KB of SRAM (0x2004FC00-0x2004FFFF)
as a `RETAINED` section for ferrite-sdk's retained RAM (device key, boot sequence, etc.).
The main RAM region is reduced to 319 KB accordingly. Do not enable any HAL or PAC
`memory-x` feature, as it would conflict with this custom linker script.

### stm32l4 PAC version

The `stm32l4` PAC must be version 0.15 with the `stm32l4x6` feature (note: the PAC
uses family-level features like `stm32l4x6`, not chip-specific ones like `stm32l4a6`).
The `rt` feature is required for RTIC's interrupt vector table integration.

### defmt version mismatch

`defmt 0.3.100` is a shim for `defmt 1.0`. Newer versions of `probe-rs` may fail to
parse the defmt section format. If you see defmt decoding errors, pin `defmt = "=0.3.10"`
in Cargo.toml.

## License

Same license as ferrite-sdk.
