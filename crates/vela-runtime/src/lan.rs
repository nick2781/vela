use qrcode::{Color, QrCode};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use tokio::net::{TcpListener, UdpSocket};
use vela_domain::{LanProxy, VelaError};

pub(super) async fn create() -> Result<LanProxy, VelaError> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .await
        .map_err(io)?;
    // A connected UDP socket selects the outbound interface without sending data.
    socket
        .connect((Ipv4Addr::new(192, 0, 2, 1), 9))
        .await
        .map_err(io)?;
    let ip = match socket.local_addr().map_err(io)?.ip() {
        IpAddr::V4(ip) if ip.is_private() => ip,
        _ => {
            return Err(VelaError::Unavailable(
                "LAN sharing requires a private IPv4 connection".into(),
            ));
        }
    };
    let listener = TcpListener::bind((ip, 0)).await.map_err(io)?;
    let port = listener.local_addr().map_err(io)?.port();
    build(
        SocketAddrV4::new(ip, port),
        uuid::Uuid::new_v4().simple().to_string(),
    )
}

fn io(error: std::io::Error) -> VelaError {
    VelaError::Io(error.kind().to_string())
}

fn build(address: SocketAddrV4, password: String) -> Result<LanProxy, VelaError> {
    let mut proxy = LanProxy {
        address,
        password,
        qr: Vec::new(),
    };
    let code = QrCode::new(proxy.url().as_bytes()).map_err(|_| VelaError::Response)?;
    proxy.qr = code
        .to_colors()
        .chunks(code.width())
        .map(|line| line.iter().map(|&color| color == Color::Dark).collect())
        .collect();
    Ok(proxy)
}

pub(super) fn demo() -> Result<LanProxy, VelaError> {
    build(
        SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 24), 17891),
        "offline-demo".into(),
    )
}
