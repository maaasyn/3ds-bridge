#![no_std]
#![no_main]

#[cfg(feature = "ble")]
mod ble;
#[cfg(feature = "ble")]
mod config;
mod dhcp;
mod diagnostics;

use bridge_core::protocol::{Input, PORT};
use embassy_executor::Spawner;
use embassy_net::udp::{PacketMetadata, UdpSocket};
use embassy_net::{Ipv4Address, Ipv4Cidr, Runner, Stack, StackResources, StaticConfigV4};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock, interrupt::software::SoftwareInterruptControl, timer::timg::TimerGroup,
};
use esp_radio::wifi::{
    AccessPointConfig, AuthMethod, ModeConfig, WifiController, WifiDevice, WifiEvent,
};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

static RADIO: StaticCell<esp_radio::Controller<'static>> = StaticCell::new();
static NETWORK: StaticCell<StackResources<3>> = StaticCell::new();
const CONSOLE: Ipv4Address = Ipv4Address::new(192, 168, 4, 2);

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    esp_println::logger::init_logger_from_env();
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 66320);
    esp_alloc::heap_allocator!(size: 64 * 1024);
    let timers = TimerGroup::new(peripherals.TIMG0);
    let interrupts = SoftwareInterruptControl::new(peripherals.SW_INTERRUPT);
    esp_rtos::start(timers.timer0, interrupts.software_interrupt0);
    let radio = RADIO.init(esp_radio::init().expect("radio init"));
    let (controller, interfaces) =
        esp_radio::wifi::new(radio, peripherals.WIFI, Default::default()).expect("Wi-Fi init");
    let network = embassy_net::Config::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(Ipv4Address::new(192, 168, 4, 1), 24),
        gateway: None,
        dns_servers: Default::default(),
    });
    // No TCP or DHCP client uses this seed. Radio is active before sampling RNG.
    let rng = esp_hal::rng::Rng::new();
    let seed = (u64::from(rng.random()) << 32) | u64::from(rng.random());
    let (stack, runner) = embassy_net::new(
        interfaces.ap,
        network,
        NETWORK.init(StackResources::new()),
        seed,
    );
    diagnostics::install();
    spawner.spawn(diagnostics::task(stack)).unwrap();
    spawner.spawn(network_task(runner)).unwrap();
    spawner.spawn(dhcp::task(stack)).unwrap();
    spawner.spawn(access_point(controller)).unwrap();
    #[cfg(feature = "ble")]
    spawner.spawn(ble::task(radio, peripherals.BT)).unwrap();
    log::info!("AP 3DS-Bridge, 192.168.4.1/24; DHCP assigns console 192.168.4.2");
    log::info!("simulation enabled: {}", cfg!(feature = "simulate"));
    send_inputs(stack).await
}

#[embassy_executor::task]
async fn network_task(mut runner: Runner<'static, WifiDevice<'static>>) {
    runner.run().await;
}

#[embassy_executor::task]
async fn access_point(mut controller: WifiController<'static>) {
    let config = ModeConfig::AccessPoint(
        AccessPointConfig::default()
            .with_ssid("3DS-Bridge".into())
            .with_password("12345678".into())
            .with_auth_method(AuthMethod::Wpa2Personal)
            .with_channel(6)
            .with_max_connections(1),
    );
    loop {
        if let Err(e) = controller.set_config(&config) {
            log::warn!("AP configuration error: {:?}", e);
            Timer::after_secs(2).await;
            continue;
        }
        match with_timeout(Duration::from_secs(10), controller.start_async()).await {
            Ok(Ok(())) => {
                log::info!(
                    "AP started: SSID=3DS-Bridge channel=6 security=WPA2-Personal max_clients=1; DHCP enabled; no DNS/Internet"
                );
                controller.wait_for_event(WifiEvent::ApStop).await;
                log::warn!("AP stopped; restarting");
            }
            result => {
                log::warn!("AP start failed: {:?}", result);
                let _ = with_timeout(Duration::from_secs(2), controller.stop_async()).await;
            }
        }
        Timer::after_secs(1).await;
    }
}

async fn send_inputs(stack: Stack<'static>) -> ! {
    let mut rx_meta = [PacketMetadata::EMPTY; 1];
    let mut tx_meta = [PacketMetadata::EMPTY; 1];
    let mut rx = [0; 32];
    let mut tx = [0; 20];
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    socket.bind(4951).expect("UDP bind");
    let epoch = Instant::now();
    let mut sent = 0u32;
    let mut dropped = 0u32;
    let mut errors = 0u32;
    let mut last_error = None;
    let mut previous_sent = 0u32;
    let mut max_late_us = 0u64;
    let mut max_send_us = 0u64;
    let mut next_log = Instant::now() + Duration::from_secs(10);
    loop {
        // Calculate each absolute deadline to avoid drift and catch-up bursts.
        let elapsed = Instant::now().duration_since(epoch).as_micros();
        let frame = elapsed * 60 / 1_000_000 + 1;
        let deadline = epoch + Duration::from_micros(frame * 1_000_000 / 60);
        Timer::at(deadline).await;
        max_late_us = max_late_us.max(Instant::now().duration_since(deadline).as_micros());
        let state = current_input(epoch);
        if stack.is_link_up() && diagnostics::associated() {
            // Bound queue wait: input updates must never wait for absent receivers.
            let send_start = Instant::now();
            match with_timeout(
                Duration::from_millis(3),
                socket.send_to(&state.encode(), (CONSOLE, PORT)),
            )
            .await
            {
                Ok(Ok(())) => sent = sent.wrapping_add(1),
                Ok(Err(error)) => {
                    errors = errors.wrapping_add(1);
                    last_error = Some(error);
                }
                Err(_) => dropped = dropped.wrapping_add(1),
            }
            max_send_us = max_send_us.max(Instant::now().duration_since(send_start).as_micros());
        }
        if Instant::now() >= next_log {
            log::info!(
                "UDP queued={}, queue timeouts={}, max_late_us={}, max_send_us={} (not delivery ACKs)",
                sent,
                dropped,
                max_late_us,
                max_send_us
            );
            log::info!(
                "UDP health: queued_in_window={} send_errors={} last_error={:?} client_associated={}; zero progress with a client suggests unresolved target IP/ARP",
                sent.wrapping_sub(previous_sent),
                errors,
                last_error,
                diagnostics::associated()
            );
            previous_sent = sent;
            max_late_us = 0;
            max_send_us = 0;
            next_log = Instant::now() + Duration::from_secs(10);
        }
    }
}

fn current_input(epoch: Instant) -> Input {
    #[cfg(feature = "simulate")]
    {
        let elapsed = Instant::now().duration_since(epoch).as_millis();
        if elapsed >= 10_000 && (elapsed - 10_000) % 4_000 < 100 {
            return Input {
                buttons: bridge_core::protocol::button::A,
                ..Input::NEUTRAL
            };
        }
    }
    let _ = epoch;
    #[cfg(feature = "ble")]
    {
        ble::input()
    }
    #[cfg(not(feature = "ble"))]
    {
        Input::NEUTRAL
    }
}
