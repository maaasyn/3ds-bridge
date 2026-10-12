//! HOGP central with one persistent controller bond.
use bridge_core::mapping_toggle::MappingToggle;
use bridge_core::{
    gamepad::State,
    hid::{ReportMap, advertises_gamepad},
    protocol::Input,
};
use core::cell::RefCell;
use embassy_futures::select::{Either, select};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_radio::ble::controller::BleConnector;
use trouble_host::prelude::*;

type Controller = ExternalController<BleConnector<'static>, 1>;
type BleStack<'a> = Stack<'a, Controller, DefaultPacketPool>;
type Client<'a> = GattClient<'a, Controller, DefaultPacketPool, 4>;

/// Periodic zero-rumble output retained during stability diagnosis.
/// BLE Link Layer supervision does not require application-level traffic.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
/// Supervision timeout requested at connect time.
const SUPERVISION_TIMEOUT: Duration = Duration::from_secs(5);
/// Xbox output report selecting all actuators at zero power.
const KEEPALIVE_REPORT: [u8; 8] = [0x0f, 0, 0, 0, 0, 0, 0, 0];

/// One rumble note: motor magnitude 0..=100 and length in ms.
///
/// The payload is the Xbox PID output Report layout used by the working
/// reference implementation: an actuator enable mask, four magnitude bytes,
/// then duration/delay/repeat. All four actuators are driven at the note's
/// magnitude because the controller ignored a partial mask in testing.
type Note = (u8, u16);

/// Brief feedback once the HID session is ready.
const CONNECT_BUZZ: Note = (60, 60);
static MAPPING: Mutex<CriticalSectionRawMutex, RefCell<MappingToggle>> =
    Mutex::new(RefCell::new(MappingToggle::new(crate::config::MAPPING)));
static FOUND: Signal<CriticalSectionRawMutex, (AddrKind, BdAddr)> = Signal::new();
pub fn restore_mapping(swapped: bool) {
    MAPPING.lock(|mapping| mapping.borrow_mut().restore(swapped));
}
pub fn input() -> Input {
    let result = MAPPING.lock(|mapping| mapping.borrow_mut().tick(Instant::now().as_millis()));
    report_mapping(result)
}
fn disconnect_input() {
    MAPPING.lock(|mapping| mapping.borrow_mut().disconnect());
}
fn report_mapping((input, changed): (Input, Option<bool>)) -> Input {
    if let Some(swapped) = changed {
        crate::storage::set_swap(swapped);
        log::info!(
            "Mapping: face swap {} (A/B and X/Y); hold L3+R3 for 2s to toggle",
            if swapped { "ON" } else { "OFF" }
        );
    }
    input
}
fn publish_gamepad(state: State) -> Input {
    let result = MAPPING.lock(|mapping| {
        mapping
            .borrow_mut()
            .update(state, Instant::now().as_millis())
    });
    report_mapping(result)
}

struct Advertisements;
impl EventHandler for Advertisements {
    fn on_adv_reports(&self, reports: bt_hci::param::LeAdvReportsIter) {
        for report in reports.flatten() {
            if advertises_gamepad(report.data) {
                FOUND.signal((report.addr_kind, report.addr));
            }
        }
    }
}

#[embassy_executor::task]
pub async fn task(
    radio: &'static esp_radio::Controller<'static>,
    bt: esp_hal::peripherals::BT<'static>,
) {
    let connector = BleConnector::new(radio, bt, Default::default()).expect("BLE controller");
    let controller = ExternalController::<_, 1>::new(connector);
    let mut resources: HostResources<DefaultPacketPool, 1, 2> = HostResources::new();
    let mut rng = esp_hal::rng::Trng::try_new().expect("radio entropy source");
    // Static random address derived from this chip's public Wi-Fi MAC.
    let mut address = esp_hal::efuse::Efuse::read_base_mac_address();
    address.reverse();
    address[5] |= 0xc0;
    let stack = trouble_host::new(controller, &mut resources)
        .set_random_address(Address::random(address))
        .set_random_generator_seed(&mut rng)
        .set_io_capabilities(IoCapabilities::NoInputNoOutput);
    drop(rng);
    if let Some(bond) = crate::storage::settings().bond {
        match stack.add_bond_information(crate::bonds::decode(bond)) {
            Ok(()) => log::info!("BLE restored saved bond"),
            Err(error) => log::error!("BLE bond restore failed: {:?}", error),
        }
    }
    let Host {
        central,
        mut runner,
        ..
    } = stack.build();
    let result = select(
        runner.run_with_handler(&Advertisements),
        reconnect(&stack, central),
    )
    .await;
    disconnect_input();
    log::error!("BLE host terminated: {:?}; restarting MCU", result);
    Timer::after_secs(2).await;
    esp_hal::system::software_reset();
}

async fn reconnect<'a>(
    stack: &'a BleStack<'a>,
    mut central: Central<'a, Controller, DefaultPacketPool>,
) {
    let mut preferred = crate::storage::settings().bond.map(|bond| {
        (
            if bond.random_address {
                AddrKind::RANDOM
            } else {
                AddrKind::PUBLIC
            },
            BdAddr::new(bond.address),
        )
    });
    let mut failures = 0u32;
    loop {
        disconnect_input();
        let found = if let Some(peer) = preferred.take() {
            log::info!("BLE reconnecting to previous peer");
            Some(peer)
        } else {
            FOUND.reset();
            log::info!("BLE scanning for HID gamepad; put controller in pairing mode");
            let mut scanner = Scanner::new(central);
            let config = ScanConfig {
                interval: Duration::from_millis(100),
                window: Duration::from_millis(50),
                ..Default::default()
            };
            let scanned = match scanner.scan(&config).await {
                Ok(session) => {
                    let found = with_timeout(Duration::from_secs(15), FOUND.wait())
                        .await
                        .ok();
                    drop(session);
                    found
                }
                Err(e) => {
                    log::warn!("scan: {:?}", e);
                    None
                }
            };
            central = scanner.into_inner();
            scanned
        };
        if let Some((kind, address)) = found {
            let filter = [(kind, &address)];
            let config = ConnectConfig {
                scan_config: ScanConfig {
                    filter_accept_list: &filter,
                    interval: Duration::from_millis(100),
                    window: Duration::from_millis(50),
                    ..Default::default()
                },
                connect_params: ConnectParams {
                    min_connection_interval: Duration::from_millis(15),
                    max_connection_interval: Duration::from_millis(30),
                    supervision_timeout: SUPERVISION_TIMEOUT,
                    ..Default::default()
                },
            };
            match with_timeout(Duration::from_secs(10), central.connect(&config)).await {
                Ok(Ok(connection)) => {
                    log::info!("BLE connected {:?}", address);
                    let result = select(
                        events(stack, &connection, kind),
                        gamepad(stack, &connection),
                    )
                    .await;
                    disconnect_input();
                    match &result {
                        Either::First(_) => {
                            // The peer closed the link; retry it directly.
                            preferred = Some((kind, address));
                        }
                        Either::Second(Err(reason)) => {
                            log::warn!("session failed: {:?}", reason);
                            failures += 1;
                        }
                        Either::Second(Ok(())) => failures = 0,
                    }
                    log::warn!("BLE session ended: {:?}", result);
                    connection.disconnect();
                    // Let the controller finish disconnecting, and back off if
                    // security keeps failing rather than spinning on the link.
                    Timer::after_millis(500).await;
                    Timer::after_secs(u64::from(failures.min(5))).await;
                }
                Ok(Err(e)) => log::warn!("BLE connect: {:?}", e),
                Err(_) => log::warn!("BLE connect timeout"),
            }
        }
        Timer::after_secs(1).await;
    }
}

async fn events(
    stack: &BleStack<'_>,
    connection: &Connection<'_, DefaultPacketPool>,
    kind: AddrKind,
) {
    loop {
        match connection.next().await {
            ConnectionEvent::Disconnected { reason } => {
                log::warn!("disconnect {:?}", reason);
                return;
            }
            ConnectionEvent::PairingFailed(e) => {
                log::warn!("pairing failed {:?}", e);
                return;
            }
            ConnectionEvent::PairingComplete {
                bond,
                security_level,
            } => {
                log::info!("paired {:?}", security_level);
                if let Some(bond) = bond.filter(|bond| bond.is_bonded) {
                    crate::storage::set_bond(crate::bonds::encode(&bond, kind));
                    log::info!("BLE bond queued for persistence");
                }
            }
            ConnectionEvent::RequestConnectionParams {
                l2cap_identifier,
                min_connection_interval,
                max_connection_interval,
                max_latency,
                supervision_timeout,
            } => {
                let params = ConnectParams {
                    min_connection_interval,
                    max_connection_interval,
                    max_latency,
                    supervision_timeout,
                    ..Default::default()
                };
                log::info!(
                    "parameter request: {:?}, L2CAP id={:?}",
                    params,
                    l2cap_identifier
                );
                match with_timeout(
                    Duration::from_secs(3),
                    connection.accept_connection_params(stack, &params, l2cap_identifier),
                )
                .await
                {
                    Ok(Ok(())) => log::info!("parameter request accepted"),
                    result => log::warn!("parameter response failed: {:?}", result),
                }
            }
            ConnectionEvent::ConnectionParamsUpdated {
                conn_interval,
                peripheral_latency,
                supervision_timeout,
            } => {
                log::info!(
                    "parameters applied: interval={:?}, latency={}, timeout={:?}",
                    conn_interval,
                    peripheral_latency,
                    supervision_timeout
                );
            }
            _ => {}
        }
    }
}

async fn gamepad<'a>(
    stack: &'a BleStack<'a>,
    connection: &Connection<'a, DefaultPacketPool>,
) -> Result<(), &'static str> {
    if !connection
        .security_level()
        .map_err(|_| "security state")?
        .encrypted()
    {
        connection.set_bondable(true).map_err(|_| "bondable")?;
        connection
            .request_security()
            .map_err(|_| "request security")?;
    }
    with_timeout(Duration::from_secs(30), async {
        while !connection
            .security_level()
            .map_err(|_| "security state")?
            .encrypted()
        {
            Timer::after_millis(50).await;
        }
        Ok::<_, &'static str>(())
    })
    .await
    .map_err(|_| "pairing timeout")??;
    let client: Client<'_> = GattClient::new(stack, connection)
        .await
        .map_err(|_| "GATT client")?;
    match select(client.task(), reports(&client)).await {
        Either::First(_) => Err("GATT runner stopped"),
        Either::Second(result) => result,
    }
}

/// Play one short buzz on the output Report when the session comes up.
///
/// Input reports are raced against the buzz window rather than ignored, so the
/// bridge never goes blind while it plays.
async fn connect_buzz(
    client: &Client<'_>,
    output: &Characteristic<[u8; 8]>,
    notifications: &mut NotificationListener<'_, 512>,
    map: &ReportMap,
) {
    let (magnitude, millis) = CONNECT_BUZZ;
    log::info!("connect buzz");
    let report = [
        // Select both motors and both trigger actuators.
        0x0f,
        magnitude,
        magnitude,
        magnitude,
        magnitude,
        // Duration is expressed in 10 ms units, capped at the field max.
        (millis / 10).min(255) as u8,
        0,
        0,
    ];
    if let Err(e) = client
        .write_characteristic_without_response(output, &report)
        .await
    {
        log::warn!("connect buzz failed: {:?}", e);
        return;
    }
    let until = Instant::now() + Duration::from_millis(u64::from(millis));
    loop {
        match select(Timer::at(until), notifications.next()).await {
            Either::First(_) => break,
            Either::Second(packet) => {
                if let Ok(state) = map.decode(packet.as_ref()) {
                    publish_gamepad(state);
                }
            }
        }
    }
}

/// Hex-encode `bytes` into `out` for logging without allocating. Returns the
/// filled prefix, or an empty string if it does not fit.
fn hex_line<'a>(bytes: &[u8], out: &'a mut [u8; 1024]) -> &'a str {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let out: &'a mut [u8; 1024] = out;
    let mut n = 0;
    for &b in bytes {
        if n + 3 > out.len() {
            return core::str::from_utf8(&out[..n]).unwrap_or("");
        }
        out[n] = HEX[(b >> 4) as usize];
        out[n + 1] = HEX[(b & 0x0f) as usize];
        out[n + 2] = b' ';
        n += 3;
    }
    core::str::from_utf8(&out[..n]).unwrap_or("")
}

async fn reports(client: &Client<'_>) -> Result<(), &'static str> {
    let (map, characteristic, service) = with_timeout(Duration::from_secs(20), async {
        let services = client
            .services_by_uuid(&Uuid::from(0x1812u16))
            .await
            .map_err(|e| {
                log::warn!("HID service {:?}", e);
                "HID service"
            })?;
        let service = services.first().ok_or("no HID service")?;
        let report_map: Characteristic<[u8; 512]> = client
            .characteristic_by_uuid(service, &Uuid::from(0x2a4bu16))
            .await
            .map_err(|_| "Report Map characteristic")?;
        let mut bytes = [0; 1024];
        let len = client
            .read_characteristic_long(&report_map, &mut bytes)
            .await
            .map_err(|_| "read Report Map")?;
        if len == bytes.len() {
            return Err("Report Map too large");
        }
        let map = ReportMap::parse(&bytes[..len]).map_err(|e| {
            log::warn!("HID map {:?}", e);
            "unsupported Report Map"
        })?;
        log::info!(
            "Report Map: {} bytes, parsed report ID {}, input report {} bytes",
            len,
            map.report_id,
            map.report_len()
        );
        // Dump the descriptor so button/axis wiring can be checked against a
        // real controller instead of inferred from HID usage conventions.
        let mut dump = [0u8; 1024];
        log::info!("Report Map bytes: {}", hex_line(&bytes[..len], &mut dump));
        let characteristic = client
            .hid_input_report(service, map.report_id)
            .await
            .map_err(|e| {
                log::warn!("input report {:?}", e);
                "input Report Reference"
            })?;
        // Report Protocol is the default in HOGP. Set it if supported.
        if let Ok(protocol) = client
            .characteristic_by_uuid::<u8>(service, &Uuid::from(0x2a4eu16))
            .await
        {
            client
                .write_characteristic_without_response(&protocol, &[1])
                .await
                .map_err(|_| "Report Protocol")?;
        }
        // HID Control Point 0x01 is Exit Suspend. An Xbox controller idles in
        // HID suspend after bonding and will not emit input reports until the
        // host wakes it, so without this the subscription stays silent.
        if let Ok(control_point) = client
            .characteristic_by_uuid::<u8>(service, &Uuid::from(0x2a4cu16))
            .await
        {
            if let Err(e) = client
                .write_characteristic_without_response(&control_point, &[1])
                .await
            {
                log::warn!("Exit Suspend: {:?}", e);
            } else {
                log::info!("sent HID Exit Suspend");
            }
        }
        // Xbox requires the Report value to be read before the CCCD is written.
        // Some firmware returns an empty first read, so retry that once.
        let mut initial = [0u8; 64];
        let mut len = client
            .read_characteristic(&characteristic, &mut initial)
            .await
            .map_err(|_| "initial Report read")?;
        if len == 0 {
            len = client
                .read_characteristic(&characteristic, &mut initial)
                .await
                .map_err(|_| "second initial Report read")?;
        }
        log::info!("initial Report read: {} bytes", len);
        Ok((map, characteristic, service.clone()))
    })
    .await
    .map_err(|_| "HID discovery timeout")??;
    let session_start = Instant::now();
    let mut reports = 0u32;
    let mut last_state: Option<Input> = None;
    let mut next_report_log = Instant::now() + Duration::from_secs(10);
    let mut notifications = with_timeout(
        Duration::from_secs(5),
        client.subscribe(&characteristic, false),
    )
    .await
    .map_err(|_| "subscribe timeout")?
    .map_err(|_| "subscribe")?;
    log::info!(
        "HID ready: report ID {}, handle {}",
        map.report_id,
        characteristic.handle
    );
    // Retain the existing periodic output for this controlled parameter-reply
    // experiment; do not confuse application inactivity with LL supervision.
    let keepalive = client
        .hid_output_report(&service)
        .await
        .map_err(|e| {
            log::warn!("output report unavailable: {:?}", e);
            "output report"
        })
        .ok();
    match &keepalive {
        Some(output) => {
            // Probe with a Write Request once. Without response the command is
            // only queued, so an ATT rejection by the controller would be
            // invisible; the response carries the real status code.
            match client.write_characteristic(output, &KEEPALIVE_REPORT).await {
                Ok(()) => log::info!("output Report accepts Write Request"),
                Err(e) => log::warn!(
                    "output Report rejected Write Request ({:?}); using write-without-response",
                    e
                ),
            }
            connect_buzz(client, output, &mut notifications, &map).await;
            log::info!("idle keepalive via output Report handle {}", output.handle);
        }
        None => log::warn!("no writable HID output Report; idle keepalive disabled"),
    }
    let mut next_keepalive = Instant::now() + KEEPALIVE_INTERVAL;
    let mut keepalives = 0u32;
    loop {
        // A timer for the next keepalive, or immediately when a report arrives.
        let deadline = Instant::now().max(next_keepalive);
        match select(Timer::at(deadline), notifications.next()).await {
            Either::First(_) => {
                if let Some(output) = &keepalive
                    && let Err(e) = client
                        .write_characteristic_without_response(output, &KEEPALIVE_REPORT)
                        .await
                {
                    log::warn!("keepalive write failed: {:?}", e);
                    return Err("keepalive");
                }
                next_keepalive = Instant::now() + KEEPALIVE_INTERVAL;
                keepalives += 1;
                if Instant::now() >= next_report_log {
                    log::info!(
                        "BLE health: uptime_s={}, reports={}, keepalives={}",
                        session_start.elapsed().as_secs(),
                        reports,
                        keepalives
                    );
                    next_report_log = Instant::now() + Duration::from_secs(10);
                }
            }
            Either::Second(packet) => {
                let bytes = packet.as_ref();
                match map.decode(bytes) {
                    Ok(state) => {
                        let source = state;
                        let state = publish_gamepad(source);
                        reports += 1;
                        // Log only on change. Reports arrive far faster than a
                        // human changes state, so logging every one would bury
                        // the serial link in noise.
                        if last_state != Some(state) {
                            // Raw mask is the untranslated device signal. The
                            // names are only correct if usage numbering matches
                            // the physical layout, which HID does not guarantee.
                            log::info!(
                                "input: {} raw=0x{:04x} xbox={:?}",
                                state.describe(),
                                map.raw_buttons(bytes),
                                source
                            );
                            last_state = Some(state);
                        }
                        if Instant::now() >= next_report_log {
                            log::info!(
                                "BLE health: uptime_s={}, reports={}, keepalives={}",
                                session_start.elapsed().as_secs(),
                                reports,
                                keepalives
                            );
                            next_report_log = Instant::now() + Duration::from_secs(10);
                        }
                    }
                    Err(e) => {
                        // Log the size mismatch: the report length the Report
                        // Map implies must equal what the controller notifies.
                        log::warn!(
                            "invalid report: {:?} (got {} bytes, want {})",
                            e,
                            bytes.len(),
                            map.report_len()
                        );
                        disconnect_input();
                        return Err("invalid report");
                    }
                }
            }
        }
    }
}
