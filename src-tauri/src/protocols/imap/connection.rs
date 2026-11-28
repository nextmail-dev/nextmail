use std::time::Duration;

use async_imap::Session;
use rustls::pki_types::ServerName;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};

use super::{map_imap_err, timeout::TimeoutStream};
use crate::{
    core::{CommandError, CommandResult, ConnectionSecurity, ImapAccountConfig},
    protocols::native_tls_connector,
};

const IMAP_IO_TIMEOUT: Duration = Duration::from_secs(60);
const IMAP_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) trait ImapTransport:
    AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send
{
}

impl<T> ImapTransport for T where T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send {}

pub(super) type BoxedImapTransport = Box<dyn ImapTransport>;

pub(super) async fn connect_session(
    account: &ImapAccountConfig,
) -> CommandResult<Session<BoxedImapTransport>> {
    let stream = tokio::time::timeout(
        IMAP_CONNECT_TIMEOUT,
        TcpStream::connect((account.host.as_str(), account.port)),
    )
    .await
    .map_err(|error| {
        crate::diagnostics::command_error("sync.imap_connection_failed", true, &error)
    })?
    .map_err(map_imap_err("sync.imap_connection_failed", true))?;
    let transport: BoxedImapTransport = match account.security {
        ConnectionSecurity::None => Box::new(TimeoutStream::new(stream, IMAP_IO_TIMEOUT)),
        ConnectionSecurity::Tls => Box::new(TimeoutStream::new(
            connect_tls(&account.host, stream).await?,
            IMAP_IO_TIMEOUT,
        )),
        ConnectionSecurity::StartTls => {
            let mut client = async_imap::Client::new(stream);
            read_greeting(&mut client).await?;
            client
                .run_command_and_check_ok("STARTTLS", None)
                .await
                .map_err(map_imap_err("sync.imap_starttls_failed", false))?;
            Box::new(TimeoutStream::new(
                connect_tls(&account.host, client.into_inner()).await?,
                IMAP_IO_TIMEOUT,
            ))
        }
    };
    let mut client = async_imap::Client::new(transport);
    if account.security != ConnectionSecurity::StartTls {
        read_greeting(&mut client).await?;
    }
    login(client, account).await
}

async fn read_greeting<T>(client: &mut async_imap::Client<T>) -> CommandResult<()>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    client
        .read_response()
        .await
        .map_err(map_imap_err("sync.imap_greeting_failed", false))?
        .ok_or_else(|| CommandError::new("sync.imap_greeting_failed"))?;
    Ok(())
}

async fn login<T>(
    client: async_imap::Client<T>,
    account: &ImapAccountConfig,
) -> CommandResult<Session<T>>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let mut session = client
        .login(&account.username, &account.password)
        .await
        .map_err(|(error, _client)| classify_login_error(&error))?;
    crate::protocols::send_imap_id_if_supported(&mut session).await;
    Ok(session)
}

/// Distinguishes server concurrency/rate-limit rejections during LOGIN from
/// genuine credential failures so adaptive session scaling shrinks safely
/// instead of falsely forcing re-authentication. Raw server text is never
/// logged or forwarded in `CommandError`.
pub(super) fn is_imap_throttle_error(error: &async_imap::error::Error) -> bool {
    match error {
        async_imap::error::Error::ConnectionLost => true,
        async_imap::error::Error::Io(io_err) => matches!(
            io_err.kind(),
            std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::BrokenPipe
        ),
        async_imap::error::Error::No(text) | async_imap::error::Error::Bad(text) => {
            is_throttle_response_text(text)
        }
        _ => false,
    }
}

pub(super) fn is_throttle_response_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "[limit]",
        "[unavailable]",
        "[inuse]",
        "too many",
        "max connection",
        "maximum number of connections",
        "connection limit",
        "simultaneous connections",
        "rate limit",
        "login frequency",
        "try again later",
        "over quota",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

#[track_caller]
fn classify_login_error(error: &async_imap::error::Error) -> CommandError {
    if is_imap_throttle_error(error) {
        crate::diagnostics::command_error("sync.imap_rate_limited", true, error)
    } else if matches!(error, async_imap::error::Error::Io(_)) {
        crate::diagnostics::command_error("sync.imap_connection_failed", true, error)
    } else {
        crate::diagnostics::command_error("sync.imap_authentication_failed", false, error)
    }
}

async fn connect_tls(
    host: &str,
    stream: TcpStream,
) -> CommandResult<tokio_rustls::client::TlsStream<TcpStream>> {
    let server_name = ServerName::try_from(host.to_owned())
        .map_err(map_imap_err("sync.server_name_invalid", false))?;
    native_tls_connector("sync.system_certificates_unavailable")?
        .connect(server_name, stream)
        .await
        .map_err(map_imap_err("sync.imap_tls_failed", true))
}
