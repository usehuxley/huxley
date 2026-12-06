//! The agent's connection to the gateway: our own rustls configuration
//! ([`crate::tls::client_config`], post-quantum key exchange only, pinned
//! CAs), under tonic. tonic's own TLS options can't restrict the key
//! exchange, so the connector does the handshake itself.

use std::sync::Arc;

use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tonic::transport::{Channel, Endpoint, Uri};

use crate::proto::agent_gateway_client::AgentGatewayClient;

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("bad gateway address: {0}")]
    Address(String),
    #[error(transparent)]
    Transport(#[from] tonic::transport::Error),
}

/// Connects to `address` (`host:port`), checking the gateway's certificate
/// for `server_name` against `config`'s pinned CAs.
pub async fn connect(
    address: &str,
    server_name: &str,
    config: Arc<rustls::ClientConfig>,
) -> Result<AgentGatewayClient<Channel>, ConnectError> {
    let name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| ConnectError::Address(server_name.to_owned()))?;
    let address = address.to_owned();
    let connector = tokio_rustls::TlsConnector::from(config);
    // The URI is only a label: the connector below decides where to go and
    // does the TLS (tonic refuses `https://` unless it does TLS itself).
    let endpoint = Endpoint::from_shared(format!("http://{server_name}"))
        .map_err(|_| ConnectError::Address(server_name.to_owned()))?
        .connect_timeout(std::time::Duration::from_secs(15));
    let channel = endpoint
        .connect_with_connector(tower::service_fn(move |_: Uri| {
            let address = address.clone();
            let connector = connector.clone();
            let name = name.clone();
            async move {
                let tcp = tokio::net::TcpStream::connect(&address).await?;
                tcp.set_nodelay(true)?;
                let tls = connector.connect(name, tcp).await?;
                Ok::<_, std::io::Error>(TokioIo::new(tls))
            }
        }))
        .await?;
    Ok(AgentGatewayClient::new(channel)
        .max_decoding_message_size(crate::service::MAX_MESSAGE_BYTES)
        .max_encoding_message_size(crate::service::MAX_MESSAGE_BYTES))
}
