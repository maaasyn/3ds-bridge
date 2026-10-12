use bridge_core::dhcp::Dhcp;
use embassy_net::{
    Stack,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};

#[embassy_executor::task]
pub async fn task(stack: Stack<'static>) {
    let mut rx_meta = [PacketMetadata::EMPTY; 2];
    let mut tx_meta = [PacketMetadata::EMPTY; 2];
    let mut rx = [0; 1200];
    let mut tx = [0; 1200];
    let mut request = [0; 576];
    let mut reply = [0; 576];
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    socket.bind(67).expect("DHCP bind");
    let mut server = Dhcp::new(|| Instant::now().as_secs());
    log::info!(
        "DHCP listening: UDP 67; lease=192.168.4.2/24 gateway/DNS=192.168.4.1 lifetime=600s (offline AP)"
    );
    loop {
        let (len, remote) = match socket.recv_from(&mut request).await {
            Ok(value) => value,
            Err(error) => {
                log::warn!("DHCP receive error: {:?}", error);
                Timer::after_millis(100).await;
                continue;
            }
        };
        if remote.endpoint.port != 68 {
            continue;
        }
        match server.respond(&request[..len], &mut reply) {
            Ok(Some(response)) => {
                log::info!(
                    "DHCP {} -> {} mac={:02x?} destination={} lease=192.168.4.2",
                    response.request,
                    response.response,
                    response.mac,
                    response.destination
                );
                match with_timeout(
                    Duration::from_millis(100),
                    socket.send_to(&reply[..response.len], (response.destination, 68)),
                )
                .await
                {
                    Ok(Ok(())) => {}
                    result => log::warn!("DHCP reply queue failed: {:?}", result),
                }
            }
            Ok(None) => log::debug!("DHCP ignored request from {:?}", remote),
            Err(error) => log::warn!("DHCP invalid packet: {:?}", error),
        }
    }
}
