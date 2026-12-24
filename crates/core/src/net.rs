//! The peer-to-peer connection (QUIC through iroh).
//!
//! The friend's app listens under an identity derived from the code. The
//! helper dials it from a throwaway identity and accepts nothing in return:
//! it has no protocol to connect to, and it lets the other side open no
//! streams and send no datagrams. That is what makes Deskside one-way.

use std::time::Duration;

use iroh::address_lookup::{
    AddressLookup, AddressLookupBuilder, AddressLookupBuilderError, DnsAddressLookup, EndpointData, EndpointInfo,
    Error as LookupError, Item, PkarrResolver,
};
use iroh::endpoint::{Builder, Connection, IdleTimeout, PortmapperConfig, QuicTransportConfig, VarInt, presets};
use iroh::tls::CaTlsConfig;
use iroh::{Endpoint, EndpointId, RelayMap, RelayMode, SecretKey, TransportAddr};
use n0_future::StreamExt as _;
use n0_future::boxed::BoxStream;

use crate::code::PairingKeys;
use crate::handshake::EXPORTER_LABEL;
use crate::protocol::ALPN;

/// How many requests may run side by side.
pub const PARALLEL_REQUESTS: u32 = 16;
/// Notice a sleeping PC or lost Wi-Fi after this long.
const IDLE: Duration = Duration::from_secs(20);
const KEEP_ALIVE: Duration = Duration::from_secs(5);

/// Which network routes to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    /// Direct when possible, through a relay otherwise.
    #[default]
    Auto,
    /// Never direct, so neither side learns the other's internet address.
    RelayOnly,
    /// For tests: a direct path only on this PC. The relay still works.
    LoopbackOnly,
}

#[derive(Debug, thiserror::Error)]
#[error("could not start networking: {0}")]
pub struct NetError(String);

fn net<E: std::fmt::Display>(error: E) -> NetError {
    NetError(format!("{error:#}"))
}

fn transport(streams: u32) -> Result<QuicTransportConfig, NetError> {
    Ok(QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(VarInt::from_u32(streams))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .datagram_receive_buffer_size(None)
        .max_idle_timeout(Some(IdleTimeout::try_from(IDLE).map_err(net)?))
        .keep_alive_interval(KEEP_ALIVE)
        .build())
}

/// `ask_router` lets this side request a temporary path in from its router,
/// the way games do, which makes a direct connection likelier. It ends with
/// the program.
fn routed(builder: Builder, route: Route, ask_router: bool) -> Result<Builder, NetError> {
    // Trust what Windows trusts, so that antivirus programs and workplaces
    // that inspect web traffic do not break the connection. The two PCs still
    // recognise each other by their own keys, never by these certificates.
    let mut builder = builder.ca_tls_config(CaTlsConfig::system());
    if let Some(proxy) = proxy() {
        builder = builder.proxy_url(proxy);
    }
    if !ask_router || route != Route::Auto {
        builder = builder.portmapper_config(PortmapperConfig::Disabled);
    }
    Ok(match route {
        Route::Auto => builder,
        Route::RelayOnly => builder.clear_ip_transports(),
        Route::LoopbackOnly => builder.clear_ip_transports().bind_addr("127.0.0.1:0").map_err(net)?,
    })
}

/// The proxy set in the environment or in Windows' settings.
fn proxy() -> Option<url::Url> {
    let named = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY"]
        .iter()
        .find_map(|n| std::env::var(n).ok())
        .filter(|v| !v.is_empty());
    parse_proxy(&named.or_else(windows_proxy)?)
}

#[cfg(windows)]
fn windows_proxy() -> Option<String> {
    let key = windows_registry::CURRENT_USER
        .open("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
        .ok()?;
    (key.get_u32("ProxyEnable").ok()? == 1)
        .then(|| key.get_string("ProxyServer").ok())
        .flatten()
}

#[cfg(not(windows))]
fn windows_proxy() -> Option<String> {
    None
}

/// Accepts `host:port` and Windows' `http=a:1;https=b:2` form.
fn parse_proxy(text: &str) -> Option<url::Url> {
    let entry = match text.split(';').find_map(|part| part.trim().strip_prefix("https=")) {
        Some(entry) => entry,
        None if text.contains('=') => return None,
        None => text.trim(),
    };
    let full = if entry.contains("://") {
        entry.to_owned()
    } else {
        format!("http://{entry}")
    };
    url::Url::parse(&full)
        .ok()
        .filter(|u| u.host().is_some() && matches!(u.scheme(), "http" | "https"))
}

/// The friend's listening endpoint. Only one stream is allowed until the
/// friend has approved the helper; see [`open_up`].
pub async fn friend_endpoint(keys: &PairingKeys, route: Route) -> Result<Endpoint, NetError> {
    let builder = Endpoint::builder(presets::N0)
        .secret_key(SecretKey::from_bytes(&keys.endpoint_secret))
        .alpns(vec![ALPN.to_vec()])
        .transport_config(transport(1)?);
    routed(builder, route, true)?.bind().await.map_err(net)
}

/// Lets an approved helper run requests in parallel.
pub fn open_up(connection: &Connection) {
    connection.set_max_concurrent_bi_streams(VarInt::from_u32(PARALLEL_REQUESTS));
}

/// The helper's dial-only endpoint. It is never published anywhere.
pub async fn helper_endpoint(route: Route) -> Result<Endpoint, NetError> {
    let builder = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .address_lookup(OnlyKnownRelays(PkarrResolver::n0_dns()))
        .address_lookup(OnlyKnownRelays(DnsAddressLookup::n0_dns()))
        .relay_mode(RelayMode::Default)
        .transport_config(transport(0)?);
    routed(builder, route, false)?.bind().await.map_err(net)
}

/// Looks up the friend, but believes only answers that name one of the public
/// relays. The friend's side writes that answer itself, so without this it
/// could make the helper connect to any address, even on the helper's own
/// network, before anyone has proven or allowed anything.
#[derive(Debug)]
struct KnownRelays<T>(T);

/// Sets up a [`KnownRelays`] once the endpoint exists.
#[derive(Debug)]
struct OnlyKnownRelays<T>(T);

impl<T: AddressLookupBuilder> AddressLookupBuilder for OnlyKnownRelays<T> {
    fn into_address_lookup(self, endpoint: &Endpoint) -> Result<impl AddressLookup, AddressLookupBuilderError> {
        Ok(KnownRelays(self.0.into_address_lookup(endpoint)?))
    }
}

impl<T: AddressLookup> AddressLookup for KnownRelays<T> {
    fn resolve(&self, id: EndpointId) -> Option<BoxStream<Result<Item, LookupError>>> {
        let known = RelayMode::Default.relay_map();
        let answers = self.0.resolve(id)?;
        Some(Box::pin(
            answers.map(move |answer| answer.map(|item| only_known(&item, &known))),
        ))
    }
}

fn only_known(item: &Item, known: &RelayMap) -> Item {
    let info = item.endpoint_info();
    let keep = |a: &&TransportAddr| matches!(a, TransportAddr::Relay(url) if known.contains(url));
    let data = EndpointData::new(info.addrs().filter(keep).cloned().collect());
    Item::new(
        EndpointInfo {
            endpoint_id: info.endpoint_id,
            data,
        },
        item.provenance(),
        item.last_updated(),
    )
}

/// Whom to dial for a given code. The matching secret is dropped at once.
pub fn friend_id(keys: &PairingKeys) -> EndpointId {
    SecretKey::from_bytes(&keys.endpoint_secret).public()
}

/// A value only the two ends of this very connection share.
pub fn channel_value(connection: &Connection) -> Result<[u8; 32], NetError> {
    let mut out = [0u8; 32];
    connection
        .export_keying_material(&mut out, EXPORTER_LABEL, b"")
        .map_err(|_| NetError("the connection was closed".into()))?;
    Ok(out)
}

/// How the two PCs are currently connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// False when traffic goes through a relay, which cannot read it.
    pub direct: bool,
    pub round_trip: Duration,
}

pub fn link(connection: &Connection) -> Option<Link> {
    let paths = connection.paths();
    let path = paths.iter().find(|p| p.is_selected())?;
    Some(Link {
        direct: path.is_ip(),
        round_trip: path.rtt(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use iroh::EndpointAddr;
    use tokio::time::timeout;

    use super::*;
    use crate::code::Code;

    /// The rule the whole design rests on: the friend's side cannot start
    /// anything towards the helper, whatever software it runs.
    #[tokio::test]
    async fn the_friend_cannot_reach_the_helper() {
        let keys = Code::random().stretch();
        let friend = friend_endpoint(&keys, Route::LoopbackOnly).await.unwrap();
        let helper = helper_endpoint(Route::LoopbackOnly).await.unwrap();
        let address = friend
            .bound_sockets()
            .into_iter()
            .fold(EndpointAddr::new(friend_id(&keys)), |a, s| a.with_ip_addr(s));
        let accept = async { friend.accept().await.unwrap().accept().unwrap().await.unwrap() };
        let (theirs, ours) = tokio::join!(accept, helper.connect(address, ALPN));
        let ours = ours.unwrap();
        assert_eq!(channel_value(&theirs).unwrap(), channel_value(&ours).unwrap());

        let wait = Duration::from_millis(1_500);
        assert!(timeout(wait, theirs.open_bi()).await.is_err(), "no two-way streams");
        assert!(timeout(wait, theirs.open_uni()).await.is_err(), "no one-way streams");
        assert!(theirs.send_datagram(vec![1u8].into()).is_err(), "no datagrams");
        // And nobody can dial the helper at all.
        let back = helper
            .bound_sockets()
            .into_iter()
            .fold(EndpointAddr::new(helper.id()), |a, s| a.with_ip_addr(s));
        assert!(!matches!(
            timeout(Duration::from_secs(3), friend.connect(back, ALPN)).await,
            Ok(Ok(_))
        ));
        // The helper's direction works.
        ours.open_bi().await.unwrap();
    }

    #[test]
    fn an_address_chosen_by_the_other_side_is_ignored() {
        let known = RelayMode::Default.relay_map();
        let good: iroh::RelayUrl = known.urls::<Vec<_>>()[0].clone();
        let evil: iroh::RelayUrl = "http://192.168.1.1:80".parse().unwrap();
        let addresses = vec![
            TransportAddr::Relay(evil),
            TransportAddr::Ip("10.0.0.5:22".parse().unwrap()),
            TransportAddr::Relay(good.clone()),
        ];
        let info = EndpointInfo {
            endpoint_id: SecretKey::generate().public(),
            data: EndpointData::new(addresses),
        };
        let kept = only_known(&Item::new(info, "test", None), &known);
        assert_eq!(
            kept.endpoint_info().addrs().cloned().collect::<Vec<_>>(),
            [TransportAddr::Relay(good)]
        );
    }

    #[test]
    fn proxies_are_read_in_every_form_windows_uses() {
        let read = |t: &str| parse_proxy(t).map(|u| u.to_string());
        assert_eq!(read("10.0.0.1:8080").as_deref(), Some("http://10.0.0.1:8080/"));
        assert_eq!(read("http=a:1;https=b:2").as_deref(), Some("http://b:2/"));
        assert_eq!(read("socks=a:1"), None);
        assert_eq!(read(""), None);
    }
}
