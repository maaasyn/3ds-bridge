//! Wi-Fi access point lifecycle and Embassy network runner.
use embassy_net::Runner;
use embassy_time::{Duration, Timer, with_timeout};
use esp_radio::wifi::{
    AccessPointConfig, AuthMethod, ModeConfig, WifiController, WifiDevice, WifiEvent,
};

#[embassy_executor::task]
pub async fn runner(mut runner: Runner<'static, WifiDevice<'static>>) {
    runner.run().await;
}

#[embassy_executor::task]
pub async fn access_point(mut controller: WifiController<'static>) {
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
