//! Single-address DHCP policy for the bridge's single-client AP.
use core::net::Ipv4Addr;
use edge_dhcp::{
    DhcpOption, MessageType, Options, Packet,
    server::{Server, ServerOptions},
};

pub const SERVER: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 1);
pub const CLIENT: Ipv4Addr = Ipv4Addr::new(192, 168, 4, 2);
const GATEWAY: [Ipv4Addr; 1] = [SERVER];

pub struct Reply {
    pub len: usize,
    pub destination: Ipv4Addr,
    pub mac: [u8; 6],
    pub request: MessageType,
    pub response: MessageType,
}

pub struct Dhcp<F: FnMut() -> u64>(Server<F, 1>);

impl<F: FnMut() -> u64> Dhcp<F> {
    pub fn new(now: F) -> Self {
        let mut server = Server::new(now, SERVER);
        server.range_start = CLIENT;
        server.range_end = CLIENT;
        Self(server)
    }

    pub fn respond(
        &mut self,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<Option<Reply>, edge_dhcp::Error> {
        let mut packet = Packet::decode(input)?;
        // edge-dhcp 0.6 uses bit 7 rather than RFC 2131's bit 15.
        // Correct at the wire boundary, without modifying registry sources.
        packet.broadcast = input[10] & 0x80 != 0;
        // Direct Ethernet clients only: no BOOTP relays or non-Ethernet hardware.
        if input[1] != 1 || input[2] != 6 || !packet.giaddr.is_unspecified() || packet.reply {
            return Ok(None);
        }
        let Some(request) = message(&packet) else {
            return Ok(None);
        };
        let mut options = ServerOptions::new(SERVER, None);
        options.gateways = &GATEWAY;
        options.dns = &GATEWAY; // Offline AP: no Internet resolver is available.
        options.lease_duration_secs = 600;
        let mut opts = Options::buf();
        let Some(reply) = self.0.handle_request(&mut opts, &options, &packet) else {
            return Ok(None);
        };
        let response = message(&reply).expect("DHCP server replies carry message type");
        let destination =
            if response == MessageType::Nak || packet.broadcast || packet.ciaddr.is_unspecified() {
                Ipv4Addr::BROADCAST
            } else {
                packet.ciaddr
            };
        let mut mac = [0; 6];
        mac.copy_from_slice(&packet.chaddr[..6]);
        let len = reply.encode(output)?.len();
        // RFC 2131: pad to the minimum BOOTP message size.
        let padded = len.max(300);
        if output.len() < padded {
            return Err(edge_dhcp::Error::BufferOverflow);
        }
        output[len..padded].fill(0);
        output[10] = if packet.broadcast { 0x80 } else { 0 };
        output[11] = 0;
        Ok(Some(Reply {
            len: padded,
            destination,
            mac,
            request,
            response,
        }))
    }
}

fn message(packet: &Packet<'_>) -> Option<MessageType> {
    packet.options.iter().find_map(|o| match o {
        DhcpOption::MessageType(m) => Some(m),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn exchange(
        server: &mut Dhcp<impl FnMut() -> u64>,
        kind: MessageType,
        ip: Ipv4Addr,
        renew: bool,
    ) -> (Reply, [u8; 576]) {
        let options = [
            DhcpOption::MessageType(kind),
            DhcpOption::RequestedIpAddress(ip),
            DhcpOption::ServerIdentifier(SERVER),
            DhcpOption::ParameterRequestList(&[1, 3, 6]),
        ];
        let packet = Packet::new_request(
            [1, 2, 3, 4, 5, 6],
            0x12345678,
            0,
            renew.then_some(ip),
            false,
            Options::new(&options),
        );
        let mut input = [0; 576];
        let bytes = packet.encode(&mut input).unwrap();
        let mut output = [0; 576];
        let reply = server.respond(bytes, &mut output).unwrap().unwrap();
        (reply, output)
    }
    #[test]
    fn offer_ack_renew_and_wrong_address() {
        let mut server = Dhcp::new(|| 0);
        for kind in [MessageType::Discover, MessageType::Request] {
            let (meta, buf) = exchange(&mut server, kind, CLIENT, false);
            assert_eq!(meta.destination, Ipv4Addr::BROADCAST);
            assert_eq!(
                meta.response,
                if kind == MessageType::Discover {
                    MessageType::Offer
                } else {
                    MessageType::Ack
                }
            );
            let packet = Packet::decode(&buf[..meta.len]).unwrap();
            assert_eq!(packet.yiaddr, CLIENT);
            assert_eq!(packet.xid, 0x12345678);
            assert!(packet.options.iter().any(
                |o| matches!(o, DhcpOption::SubnetMask(ip) if ip == Ipv4Addr::new(255,255,255,0))
            ));
            assert!(packet.options.iter().any(
                |o| matches!(o, DhcpOption::Router(ips) if ips.iter().next() == Some(SERVER))
            ));
            assert!(packet.options.iter().any(|o| matches!(o, DhcpOption::DomainNameServer(ips) if ips.iter().next() == Some(SERVER))));
            assert!(meta.len >= 300);
        }
        assert_eq!(
            exchange(&mut server, MessageType::Request, CLIENT, true)
                .0
                .destination,
            CLIENT
        );
        assert_eq!(
            exchange(&mut server, MessageType::Request, SERVER, false)
                .0
                .response,
            MessageType::Nak
        );
    }
    #[test]
    fn rfc_broadcast_flag_is_bit_15() {
        let mut server = Dhcp::new(|| 0);
        let opts = [
            DhcpOption::MessageType(MessageType::Request),
            DhcpOption::RequestedIpAddress(CLIENT),
        ];
        let packet = Packet::new_request(
            [1, 2, 3, 4, 5, 6],
            7,
            0,
            Some(CLIENT),
            false,
            Options::new(&opts),
        );
        let mut wire = [0; 576];
        let len = packet.encode(&mut wire).unwrap().len();
        wire[10] = 0x80;
        let mut output = [0; 576];
        let reply = server.respond(&wire[..len], &mut output).unwrap().unwrap();
        assert_eq!(reply.destination, Ipv4Addr::BROADCAST);
        assert_eq!(&output[10..12], &[0x80, 0]);
    }

    #[test]
    fn malformed_input_is_rejected() {
        let mut server = Dhcp::new(|| 0);
        for len in 0..240 {
            assert!(server.respond(&[0; 240][..len], &mut [0; 576]).is_err());
        }
    }
}
