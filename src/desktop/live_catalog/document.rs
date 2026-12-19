use super::{
    Catalog, Credentials, Issue, Kind, MAX_CA_BYTES, MAX_OBJECTS, ca_path, database, port,
};
use crate::desktop::profile::{Environment, Field, ProfileDraft};
use futures_util::TryStreamExt;
use mongodb::{
    Client,
    bson::doc,
    error::ErrorKind,
    options::{ClientOptions, Credential, ServerAddress, Tls, TlsOptions},
};
use redis::{AsyncConnectionConfig, RedisConnectionInfo, aio::MultiplexedConnection};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf},
    net::TcpStream,
};
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncWriteCompatExt};

const REDIS_READ_LIMIT: usize = 4 * 1024 * 1024;

fn check_production_login(draft: &ProfileDraft, credentials: &Credentials) -> Result<(), Issue> {
    if draft.session.environment == Environment::Production {
        super::user(credentials)?;
        if credentials.password.is_empty() {
            return Err(Issue::MissingPassword);
        }
    }
    Ok(())
}

pub(super) fn mongo_issue(error: mongodb::error::Error) -> Issue {
    match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => Issue::Authentication,
        ErrorKind::Command(error) if error.code == 13 => Issue::Permission,
        ErrorKind::Command(error) if error.code == 18 => Issue::Authentication,
        ErrorKind::InvalidTlsConfig { .. } => Issue::InvalidCa,
        ErrorKind::DnsResolve { .. } => Issue::Dns,
        ErrorKind::Io(error)
            if error
                .get_ref()
                .is_some_and(|cause| cause.is::<rustls::Error>()) =>
        {
            Issue::Tls
        }
        ErrorKind::Io(error) if error.kind() != io::ErrorKind::InvalidData => {
            Issue::network(error.kind())
        }
        _ => Issue::Unavailable,
    }
}

pub(super) async fn mongo_client(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Client, Issue> {
    check_production_login(draft, credentials)?;
    let tls = TlsOptions::builder()
        .ca_file_path(ca_path(draft).await?.map(|path| path.to_path_buf()))
        .build();
    let credential = (!credentials.user.trim().is_empty()).then(|| {
        Credential::builder()
            .username(credentials.user.trim().to_owned())
            .password(credentials.password.as_str().to_owned())
            .source("admin".to_owned())
            .build()
    });
    if credential.is_none() && !credentials.password.is_empty() {
        return Err(Issue::MissingUser);
    }
    let options = ClientOptions::builder()
        .hosts(vec![ServerAddress::Tcp {
            host: draft.value(Field::Host).to_owned(),
            port: Some(port(draft)?),
        }])
        .tls(Tls::Enabled(tls))
        .credential(credential)
        .direct_connection(true)
        .connect_timeout(Duration::from_secs(5))
        .server_selection_timeout(Duration::from_secs(7))
        .max_pool_size(1)
        .retry_reads(false)
        .retry_writes(false)
        .build();
    Client::with_options(options).map_err(mongo_issue)
}

pub(super) async fn probe_mongo(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<(), Issue> {
    let name = database(draft)?;
    let client = mongo_client(draft, credentials).await?;
    let result = client
        .database(name)
        .run_cursor_command(doc! {
            "listCollections": 1,
            "nameOnly": true,
            "authorizedCollections": true,
            "cursor": { "batchSize": 0 }
        })
        .batch_size(0)
        .await
        .map(|_| ())
        .map_err(mongo_issue);
    client.shutdown().await;
    result
}

pub(super) async fn mongo(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Catalog, Issue> {
    let name = database(draft)?;
    let client = mongo_client(draft, credentials).await?;
    let mut result = client
        .database(name)
        .run_cursor_command(doc! {
            "listCollections": 1,
            "nameOnly": true,
            "authorizedCollections": true,
            "cursor": { "batchSize": 64 }
        })
        .batch_size(64)
        .await
        .map_err(mongo_issue)?;
    let mut catalog = Catalog::default();
    let mut seen = 0;
    while let Some(object) = result.try_next().await.map_err(mongo_issue)? {
        seen += 1;
        if seen > MAX_OBJECTS {
            catalog.limited = true;
            break;
        }
        let (Ok(object_name), Ok(object_type)) = (object.get_str("name"), object.get_str("type"))
        else {
            continue;
        };
        let kind = match object_type {
            "view" => Kind::View,
            "collection" | "timeseries" => Kind::Collection,
            _ => continue,
        };
        catalog.push(false, name.to_owned(), kind, object_name.to_owned());
    }
    Ok(catalog)
}

pub(super) async fn redis_connection(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<(MultiplexedConnection, StopRedisDriver), Issue> {
    check_production_login(draft, credentials)?;
    let host = draft.value(Field::Host);
    let socket = TcpStream::connect((host, port(draft)?))
        .await
        .map_err(|error| Issue::network(error.kind()))?;
    let mut connector = async_native_tls::TlsConnector::new();
    if let Some(path) = ca_path(draft).await? {
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| Issue::InvalidCa)?;
        let mut bytes = Vec::new();
        file.take(MAX_CA_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| Issue::InvalidCa)?;
        if bytes.len() as u64 > MAX_CA_BYTES {
            return Err(Issue::InvalidCa);
        }
        let certificate = async_native_tls::Certificate::from_pem(&bytes)
            .or_else(|_| async_native_tls::Certificate::from_der(&bytes))
            .map_err(|_| Issue::InvalidCa)?;
        connector = connector.add_root_certificate(certificate);
    }
    let stream = connector
        .connect(host, socket.compat_write())
        .await
        .map_err(|_| Issue::Tls)?
        .compat();
    let stream = BoundedRedisStream {
        stream,
        remaining: REDIS_READ_LIMIT,
    };
    open_redis_session(stream, credentials).await
}

async fn open_redis_session(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    credentials: &Credentials,
) -> Result<(MultiplexedConnection, StopRedisDriver), Issue> {
    // Send AUTH ourselves. The driver's RESP2 setup can retry without the
    // supplied username when a server does not support named ACL users.
    let settings = RedisConnectionInfo::default()
        .set_protocol(redis::ProtocolVersion::RESP2)
        .set_skip_set_lib_name();
    let (mut connection, driver) =
        MultiplexedConnection::new_with_config(&settings, stream, AsyncConnectionConfig::new())
            .await
            .map_err(redis_issue)?;
    let driver = StopRedisDriver(tokio::spawn(driver));
    let username = credentials.user.trim();
    if !username.is_empty() || !credentials.password.is_empty() {
        let mut auth = redis::cmd("AUTH");
        if !username.is_empty() {
            auth.arg(username);
        }
        let reply = auth
            .arg(credentials.password.as_str())
            .query_async::<redis::Value>(&mut connection)
            .await
            .map_err(redis_issue)?;
        if reply != redis::Value::Okay {
            return Err(Issue::Authentication);
        }
    }
    Ok((connection, driver))
}

pub(super) async fn probe_redis(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<(), Issue> {
    let (mut connection, _driver) = redis_connection(draft, credentials).await?;
    // AUTH already verified a named or password-only session. Anonymous local
    // profiles need a harmless round trip to verify this is a Redis endpoint.
    if credentials.user.trim().is_empty() && credentials.password.is_empty() {
        let reply = redis::cmd("PING")
            .query_async::<String>(&mut connection)
            .await
            .map_err(redis_issue)?;
        if reply != "PONG" {
            return Err(Issue::Unavailable);
        }
    }
    Ok(())
}

pub(super) async fn redis(
    draft: &ProfileDraft,
    credentials: &Credentials,
) -> Result<Catalog, Issue> {
    probe_redis(draft, credentials).await?;
    Ok(Catalog::default())
}

pub(super) fn redis_issue(error: redis::RedisError) -> Issue {
    match error.code() {
        Some("NOPERM") => Issue::Permission,
        Some("NOAUTH" | "WRONGPASS") => Issue::Authentication,
        _ if error.kind() == redis::ErrorKind::AuthenticationFailed => Issue::Authentication,
        _ if error.is_timeout() => Issue::Timeout,
        _ if error.is_connection_refusal() => Issue::ConnectionRefused,
        _ => Issue::Unavailable,
    }
}

pub(super) struct StopRedisDriver(tokio::task::JoinHandle<()>);

impl Drop for StopRedisDriver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct BoundedRedisStream<S> {
    stream: S,
    remaining: usize,
}

impl<S: AsyncRead + Unpin> AsyncRead for BoundedRedisStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.remaining == 0 {
            return Poll::Ready(Err(io::Error::other(
                "Redis catalog response limit reached",
            )));
        }
        let max = self.remaining.min(buffer.remaining());
        let mut limited = ReadBuf::new(buffer.initialize_unfilled_to(max));
        let result = Pin::new(&mut self.stream).poll_read(cx, &mut limited);
        let received = limited.filled().len();
        buffer.advance(received);
        self.remaining -= received;
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for BoundedRedisStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buffer)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::profile::Engine;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn production_connectors_reject_incomplete_logins_before_opening_a_socket() {
        let runtime = super::super::runtime().expect("fixture runtime");
        runtime.block_on(async {
            let mut draft = ProfileDraft::default();
            draft.live = true;
            draft.session.environment = Environment::Production;
            for engine in [Engine::Redis, Engine::Mongo] {
                draft.select_engine(engine);
                for (user, password, expected) in [
                    ("", "", Issue::MissingUser),
                    (" ", "fixture", Issue::MissingUser),
                    ("reader", "", Issue::MissingPassword),
                ] {
                    let auth = Credentials::new(user.into(), password.into());
                    let issue = match engine {
                        Engine::Redis => redis_connection(&draft, &auth).await.err(),
                        Engine::Mongo => mongo_client(&draft, &auth).await.err(),
                        _ => unreachable!(),
                    };
                    assert_eq!(issue, Some(expected));
                }
            }
            let named = Credentials::new("reader".into(), "fixture".into());
            assert_eq!(check_production_login(&draft, &named), Ok(()));
            draft.session.environment = Environment::Local;
            let anonymous = Credentials::new(String::new(), String::new());
            assert_eq!(check_production_login(&draft, &anonymous), Ok(()));
        });
    }

    #[test]
    fn redis_authenticates_the_requested_identity_before_returning_the_session() {
        super::super::runtime()
            .expect("fixture runtime")
            .block_on(async {
                for (user, password, arguments, reply, accepted) in [
                    (
                        "reader",
                        "fixture",
                        vec!["reader", "fixture"],
                        "+OK\r\n",
                        true,
                    ),
                    ("reader", "", vec!["reader", ""], "+OK\r\n", true),
                    ("", "fixture", vec!["fixture"], "+OK\r\n", true),
                    (
                        "reader",
                        "fixture",
                        vec!["reader", "fixture"],
                        "-ERR wrong number of arguments for 'auth' command\r\n",
                        false,
                    ),
                    (
                        "reader",
                        "fixture",
                        vec!["reader", "fixture"],
                        ":1\r\n",
                        false,
                    ),
                ] {
                    let (client, mut server) = tokio::io::duplex(512);
                    let fixture = tokio::spawn(async move {
                        let mut auth = redis::cmd("AUTH");
                        for argument in arguments {
                            auth.arg(argument);
                        }
                        let expected = auth.get_packed_command();
                        let mut received = vec![0; expected.len()];
                        server.read_exact(&mut received).await.unwrap();
                        assert_eq!(received, expected);
                        server.write_all(reply.as_bytes()).await.unwrap();
                        let mut extra = Vec::new();
                        server.read_to_end(&mut extra).await.unwrap();
                        assert!(extra.is_empty(), "unexpected Redis command after AUTH");
                    });
                    let auth = Credentials::new(user.into(), password.into());
                    let result = tokio::time::timeout(
                        Duration::from_secs(2),
                        open_redis_session(client, &auth),
                    )
                    .await
                    .expect("Redis setup must never retry with a different identity");
                    assert_eq!(result.is_ok(), accepted);
                    drop(result);
                    fixture.await.unwrap();
                }
                let (client, mut server) = tokio::io::duplex(512);
                let anonymous = Credentials::new(String::new(), String::new());
                let session = open_redis_session(client, &anonymous).await.unwrap();
                drop(session);
                let mut commands = Vec::new();
                server.read_to_end(&mut commands).await.unwrap();
                assert!(commands.is_empty());
            });
    }
}
