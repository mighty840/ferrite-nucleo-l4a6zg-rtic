//! RTIC v1 ferrite-sdk example for the STM32 Nucleo-L4A6ZG.
//!
//! Uses cortex-m-rtic 1.1 with a TIM2-based 1 Hz hardware interrupt
//! for periodic heartbeat and metric collection. Demonstrates device key
//! provisioning, metric collection, and chunk encoding with RTIC's
//! priority-based task model.
//!
//! Chunks are logged over RTT and can be forwarded to the ferrite-server
//! using the `rtt_bridge.py` script.
//!
//! **Important:** Use `probe-rs attach` (not `probe-rs run`) for RTT
//! monitoring, as `probe-rs run` causes repeated resets on this board.
//! Flash first with `probe-rs download`, then attach separately.
//!
//! LEDs:
//!   - LD2 (blue, PB7): triple flash on boot, blinks during chunk encoding
//!   - LD1 (green, PC7): toggled by heartbeat (1 Hz)

#![no_std]
#![no_main]

use defmt_rtt as _;
use panic_probe as _;

mod build_id {
    pub fn get() -> u64 {
        env!("FERRITE_BUILD_ID").parse().unwrap_or(0)
    }
}

#[rtic::app(device = stm32l4::stm32l4x6, peripherals = true)]
mod app {
    use core::sync::atomic::{AtomicU32, Ordering};

    use ferrite_sdk::{RamRegion, SdkConfig};

    /// Seconds counter used as ticks_fn for ferrite-sdk.
    static UPTIME_S: AtomicU32 = AtomicU32::new(0);

    #[shared]
    struct Shared {}

    #[local]
    struct Local {
        gpiob: stm32l4::stm32l4x6::GPIOB,
        gpioc: stm32l4::stm32l4x6::GPIOC,
        tim2: stm32l4::stm32l4x6::TIM2,
        counter: u32,
        led_green_on: bool,
    }

    #[init]
    fn init(cx: init::Context) -> (Shared, Local, init::Monotonics) {
        let device = cx.device;

        // Enable GPIOB, GPIOC, and TIM2 clocks
        device
            .RCC
            .ahb2enr
            .modify(|_, w| w.gpioben().set_bit().gpiocen().set_bit());
        device.RCC.apb1enr1.modify(|_, w| w.tim2en().set_bit());
        cortex_m::asm::dsb();

        // Configure PB7 (blue LED) as push-pull output
        device.GPIOB.moder.modify(|r, w| unsafe {
            w.bits((r.bits() & !(0b11 << 14)) | (0b01 << 14))
        });
        device
            .GPIOB
            .otyper
            .modify(|r, w| unsafe { w.bits(r.bits() & !(1 << 7)) });

        // Configure PC7 (green LED) as push-pull output
        device.GPIOC.moder.modify(|r, w| unsafe {
            w.bits((r.bits() & !(0b11 << 14)) | (0b01 << 14))
        });
        device
            .GPIOC
            .otyper
            .modify(|r, w| unsafe { w.bits(r.bits() & !(1 << 7)) });

        // Boot indicator: triple blue flash
        for _ in 0..3 {
            device
                .GPIOB
                .bsrr
                .write(|w| unsafe { w.bits(1 << 7) }); // set PB7
            cortex_m::asm::delay(400_000); // ~100 ms at 4 MHz
            device
                .GPIOB
                .bsrr
                .write(|w| unsafe { w.bits(1 << (7 + 16)) }); // reset PB7
            cortex_m::asm::delay(400_000);
        }
        cortex_m::asm::delay(1_200_000); // ~300 ms pause

        // Initialize ferrite-sdk
        ferrite_sdk::init(SdkConfig {
            device_id: "nucleo-l4a6zg-rtic-01",
            firmware_version: env!("CARGO_PKG_VERSION"),
            build_id: super::build_id::get(),
            ticks_fn: || UPTIME_S.load(Ordering::Relaxed) as u64 * 1000,
            ram_regions: &[RamRegion {
                start: 0x20000000,
                end: 0x20050000,
            }],
        });

        // Provision device key (persisted in retained RAM across resets)
        let _dk = ferrite_sdk::provision_device_key(0xA3, super::build_id::get() as u32);
        defmt::info!(
            "boot ok, device_key={:08x}",
            ferrite_sdk::device_key::device_key().unwrap_or(0)
        );

        // Configure TIM2 for 1 Hz interrupt (4 MHz MSI default clock)
        // PSC = 3999 -> 1 kHz tick, ARR = 999 -> 1 Hz overflow
        device.TIM2.psc.write(|w| unsafe { w.bits(3999) });
        device.TIM2.arr.write(|w| w.bits(999));
        device.TIM2.dier.write(|w| w.uie().set_bit()); // update interrupt enable
        device.TIM2.cr1.write(|w| w.cen().set_bit()); // start timer

        (
            Shared {},
            Local {
                gpiob: device.GPIOB,
                gpioc: device.GPIOC,
                tim2: device.TIM2,
                counter: 0,
                led_green_on: false,
            },
            init::Monotonics(),
        )
    }

    #[idle]
    fn idle(_cx: idle::Context) -> ! {
        loop {
            cortex_m::asm::wfi();
        }
    }

    /// TIM2 update interrupt — fires at 1 Hz.
    #[task(binds = TIM2, local = [counter, led_green_on, gpioc, gpiob, tim2])]
    fn tick(cx: tick::Context) {
        let tim2 = cx.local.tim2;
        let counter = cx.local.counter;
        let led_on = cx.local.led_green_on;
        let gpioc = cx.local.gpioc;
        let gpiob = cx.local.gpiob;

        // Clear the update interrupt flag
        tim2.sr.modify(|_, w| w.uif().clear_bit());

        *counter += 1;
        UPTIME_S.store(*counter, Ordering::Relaxed);
        *led_on = !*led_on;

        // Toggle green LED (PC7)
        if *led_on {
            gpioc.bsrr.write(|w| unsafe { w.bits(1 << 7) }); // set PC7
        } else {
            gpioc
                .bsrr
                .write(|w| unsafe { w.bits(1 << (7 + 16)) }); // reset PC7
        }

        // Record metrics
        let _ = ferrite_sdk::metric_increment!("loop_count");
        let _ = ferrite_sdk::metric_gauge!("uptime_seconds", *counter);

        // Encode heartbeat chunk (blue LED on during encoding)
        gpiob.bsrr.write(|w| unsafe { w.bits(1 << 7) }); // blue on
        let mut buf: [u8; 256] = [0u8; 256];
        let mut len: usize = 0;
        ferrite_sdk::sdk::with_sdk(|state| {
            let uptime = ferrite_sdk::metrics::ticks();
            let dk = ferrite_sdk::device_key::device_key().unwrap_or(0);
            state.encoder.encode_heartbeat(
                uptime,
                0,
                state.metrics.len() as u32,
                state.trace.frames_lost(),
                dk,
                |chunk| {
                    buf[..chunk.len()].copy_from_slice(chunk);
                    len = chunk.len();
                },
            );
        });
        if len > 0 {
            defmt::info!("CHUNK:{=[u8]:x}", &buf[..len]);
        }

        // Encode metric chunks every 5 seconds
        if *counter % 5 == 0 {
            ferrite_sdk::sdk::with_sdk(|state| {
                state.encoder.encode_metrics(state.metrics.iter(), |chunk| {
                    defmt::info!("CHUNK:{=[u8]:x}", chunk);
                });
            });
        }
        gpiob
            .bsrr
            .write(|w| unsafe { w.bits(1 << (7 + 16)) }); // blue off

        if *counter % 10 == 0 {
            defmt::info!("iteration {}", *counter);
        }
    }
}
