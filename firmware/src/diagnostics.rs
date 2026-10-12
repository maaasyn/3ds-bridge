//! Copy radio events into a bounded queue; format logs outside radio callbacks.
use core::sync::atomic::{AtomicBool, Ordering};

use embassy_net::Stack;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use embassy_time::{Duration, with_timeout};
use esp_radio::wifi::event::{ApStaConnected, ApStaDisconnected, ApStop, EventExt};

static ASSOCIATED: AtomicBool = AtomicBool::new(false);
static LOST_EVENTS: AtomicBool = AtomicBool::new(false);
static EVENTS: Channel<CriticalSectionRawMutex, ClientEvent, 8> = Channel::new();

struct ClientEvent {
    mac: [u8; 6],
    aid: u8,
    reason: Option<u16>,
}

pub fn associated() -> bool {
    ASSOCIATED.load(Ordering::Relaxed)
}

pub fn install() {
    ApStaConnected::update_handler(|event| {
        ASSOCIATED.store(true, Ordering::Relaxed);
        enqueue(event.mac(), event.aid(), None);
    });
    ApStaDisconnected::update_handler(|event| {
        ASSOCIATED.store(false, Ordering::Relaxed);
        enqueue(event.mac(), event.aid(), Some(event.reason()));
    });
    ApStop::update_handler(|_| ASSOCIATED.store(false, Ordering::Relaxed));
}

fn enqueue(mac: &[u8], aid: u8, reason: Option<u16>) {
    let Ok(mac) = <[u8; 6]>::try_from(mac) else {
        return;
    };
    if EVENTS.try_send(ClientEvent { mac, aid, reason }).is_err() {
        LOST_EVENTS.store(true, Ordering::Relaxed);
    }
}

#[embassy_executor::task]
pub async fn task(stack: Stack<'static>) {
    loop {
        match with_timeout(Duration::from_secs(10), EVENTS.receive()).await {
            Ok(event) => {
                let [a, b, c, d, e, f] = event.mac;
                if let Some(reason) = event.reason {
                    log::warn!(
                        "Wi-Fi client left: mac={a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x} aid={} reason={} (radio reason code)",
                        event.aid,
                        reason
                    );
                } else {
                    log::info!(
                        "Wi-Fi client joined: mac={a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x} aid={}; association only, IP not verified",
                        event.aid
                    );
                }
            }
            Err(_) => {
                log::info!(
                    "Wi-Fi health: ap_link={} local_ipv4_ready={} client_associated={} event_queue_overflow={}; target=192.168.4.2:4950 DHCP=on",
                    stack.is_link_up(),
                    stack.is_config_up(),
                    associated(),
                    LOST_EVENTS.load(Ordering::Relaxed)
                );
            }
        }
    }
}
