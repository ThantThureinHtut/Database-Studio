//! Read-only, bounded Redis key browsing for the native Explorer.

use super::{
    Credentials, Issue, MAX_NAME_BYTES, check_direct_target,
    document::{redis_connection, redis_issue},
    read::ReadIssue,
};
use crate::desktop::profile::{Engine, Environment, ProfileDraft};
use redis::{RedisError, aio::MultiplexedConnection};
use std::{collections::BTreeSet, fmt::Write as _};

const SCAN_STEPS: usize = 12;
const SCAN_COUNT: usize = 32;
const TARGET_PAGE_SIZE: usize = 32;
const MAX_PAGE_SIZE: usize = 256;
const PREVIEW_ITEMS: usize = 8;
const STREAM_FIELDS: usize = 4;
const STRING_BYTES: usize = 1024;
const ITEM_BYTES: usize = 128;
const DISPLAY_BYTES: usize = 8192;

#[derive(Debug)]
pub struct KeyPage {
    pub keys: Vec<String>,
    pub next_cursor: Option<u64>,
    pub limited: bool,
}

#[derive(Debug)]
pub struct KeyPreview {
    pub kind: String,
    pub ttl: KeyTtl,
    pub value: Result<ValuePreview, ReadIssue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyTtl {
    Persistent,
    Milliseconds(u64),
}

#[derive(Debug, Default)]
pub struct ValuePreview {
    pub text: String,
    pub limited: bool,
}

fn validate_target(draft: &ProfileDraft) -> Result<(), ReadIssue> {
    check_direct_target(draft).map_err(ReadIssue::Catalog)?;
    if draft.engine != Engine::Redis {
        return Err(ReadIssue::Catalog(Issue::UnsupportedTransport));
    }
    Ok(())
}

pub(super) fn check_scan_target(draft: &ProfileDraft) -> Result<(), ReadIssue> {
    validate_target(draft)?;
    if !draft.allows_redis_key_scan() {
        return Err(ReadIssue::KeyListingDisabled);
    }
    Ok(())
}

fn unsafe_control(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn supported_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(unsafe_control)
}

fn scan_pattern(prefix: &str) -> Result<String, ReadIssue> {
    if !prefix.is_empty() && !supported_name(prefix) {
        return Err(ReadIssue::InvalidKeyPrefix);
    }
    let mut pattern = String::with_capacity(prefix.len().saturating_add(1));
    for character in prefix.chars() {
        if matches!(character, '*' | '?' | '[' | ']' | '\\') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('*');
    Ok(pattern)
}

pub(super) async fn scan(
    draft: &ProfileDraft,
    auth: &Credentials,
    prefix: String,
    mut cursor: u64,
) -> Result<KeyPage, ReadIssue> {
    check_scan_target(draft)?;
    let pattern = scan_pattern(&prefix)?;
    let (mut connection, _driver) = redis_connection(draft, auth)
        .await
        .map_err(ReadIssue::Catalog)?;
    let mut keys = BTreeSet::new();
    let mut limited = false;
    for _ in 0..SCAN_STEPS {
        let (next, batch): (u64, Vec<Vec<u8>>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg(&pattern)
            .arg("COUNT")
            .arg(SCAN_COUNT)
            .query_async(&mut connection)
            .await
            .map_err(read_error)?;
        for bytes in batch {
            let Ok(key) = String::from_utf8(bytes) else {
                limited = true;
                continue;
            };
            if !key.starts_with(&prefix) {
                continue;
            }
            if !supported_name(&key) || (keys.len() == MAX_PAGE_SIZE && !keys.contains(&key)) {
                limited = true;
                continue;
            }
            keys.insert(key);
        }
        cursor = next;
        if cursor == 0 || keys.len() >= TARGET_PAGE_SIZE {
            break;
        }
    }
    Ok(KeyPage {
        keys: keys.into_iter().collect(),
        next_cursor: (cursor != 0).then_some(cursor),
        limited,
    })
}

pub(super) async fn inspect(
    draft: &ProfileDraft,
    auth: &Credentials,
    key: String,
) -> Result<KeyPreview, ReadIssue> {
    validate_target(draft)?;
    if !supported_name(&key) {
        return Err(ReadIssue::InvalidKeyName);
    }
    let (mut connection, _driver) = redis_connection(draft, auth)
        .await
        .map_err(ReadIssue::Catalog)?;
    inspect_key(&mut connection, &key, draft.session.environment).await
}

async fn inspect_key(
    connection: &mut MultiplexedConnection,
    key: &str,
    environment: Environment,
) -> Result<KeyPreview, ReadIssue> {
    // An account may be able to read TYPE or PTTL without permission to
    // preview the value. Hide even the existence of an unreadable key.
    let protected = environment == Environment::Production;
    let metadata_issue = |issue| {
        if protected {
            ReadIssue::KeyUnavailable
        } else {
            issue
        }
    };
    let (mut kind, mut ttl) = metadata(connection, key).await.map_err(metadata_issue)?;
    let mut value = preview(connection, key, &kind).await;
    if value.is_ok() {
        // A key may expire or change type while a separate preview command runs.
        let (current_kind, current_ttl) =
            metadata(connection, key).await.map_err(metadata_issue)?;
        if kind != current_kind {
            kind = current_kind;
            value = Err(ReadIssue::KeyTypeChanged);
        }
        ttl = current_ttl;
    }
    if protected && value.is_err() {
        return Err(ReadIssue::KeyUnavailable);
    }
    Ok(KeyPreview { kind, ttl, value })
}

async fn metadata(
    connection: &mut MultiplexedConnection,
    key: &str,
) -> Result<(String, KeyTtl), ReadIssue> {
    let (kind, ttl): (String, i64) = redis::pipe()
        .cmd("TYPE")
        .arg(key)
        .cmd("PTTL")
        .arg(key)
        .query_async(connection)
        .await
        .map_err(read_error)?;
    if kind == "none" || ttl == -2 {
        return Err(ReadIssue::MissingKey);
    }
    let ttl = match ttl {
        -1 => KeyTtl::Persistent,
        0.. => KeyTtl::Milliseconds(ttl as u64),
        _ => return Err(ReadIssue::Unavailable),
    };
    if kind.len() > 64 || kind.chars().any(unsafe_control) {
        return Err(ReadIssue::UnsupportedKeyType);
    }
    Ok((kind, ttl))
}

type BytePairs = Vec<(Vec<u8>, Vec<u8>)>;
type StreamEntries = Vec<(Vec<u8>, BytePairs)>;

async fn preview(
    connection: &mut MultiplexedConnection,
    key: &str,
    kind: &str,
) -> Result<ValuePreview, ReadIssue> {
    let mut output = ValuePreview::default();
    match kind {
        "string" => {
            // GETRANGE includes the end offset. The extra byte tells us if we clipped it.
            let bytes: Vec<u8> = redis::cmd("GETRANGE")
                .arg(key)
                .arg(0)
                .arg(STRING_BYTES)
                .query_async(connection)
                .await
                .map_err(read_error)?;
            output.value(&bytes, STRING_BYTES);
        }
        "list" => {
            let items: Vec<Vec<u8>> = redis::cmd("LRANGE")
                .arg(key)
                .arg(0)
                .arg(PREVIEW_ITEMS)
                .query_async(connection)
                .await
                .map_err(read_error)?;
            output.items(&items);
        }
        "hash" => {
            let (cursor, items): (u64, BytePairs) = redis::cmd("HSCAN")
                .arg(key)
                .arg(0)
                .arg("COUNT")
                .arg(PREVIEW_ITEMS)
                .query_async(connection)
                .await
                .map_err(read_error)?;
            output.limited = cursor != 0;
            output.pairs(&items, PREVIEW_ITEMS, "", ": ");
        }
        "set" => {
            let (cursor, items): (u64, Vec<Vec<u8>>) = redis::cmd("SSCAN")
                .arg(key)
                .arg(0)
                .arg("COUNT")
                .arg(PREVIEW_ITEMS)
                .query_async(connection)
                .await
                .map_err(read_error)?;
            output.limited = cursor != 0;
            output.items(&items);
        }
        "zset" => {
            let items: BytePairs = redis::cmd("ZRANGE")
                .arg(key)
                .arg(0)
                .arg(PREVIEW_ITEMS)
                .arg("WITHSCORES")
                .query_async(connection)
                .await
                .map_err(read_error)?;
            output.pairs(&items, PREVIEW_ITEMS, "", "  Score ");
        }
        "stream" => {
            let items: StreamEntries = redis::cmd("XRANGE")
                .arg(key)
                .arg("-")
                .arg("+")
                .arg("COUNT")
                .arg(PREVIEW_ITEMS + 1)
                .query_async(connection)
                .await
                .map_err(read_error)?;
            output.limited = items.len() > PREVIEW_ITEMS;
            for (id, fields) in items.iter().take(PREVIEW_ITEMS) {
                output.value(id, ITEM_BYTES);
                output.add("\n");
                output.pairs(fields, STREAM_FIELDS, "  ", ": ");
            }
        }
        _ => return Err(ReadIssue::UnsupportedKeyType),
    }
    if output.text.is_empty() && output.limited {
        output.add("No values in this preview.");
    }
    Ok(output)
}

impl ValuePreview {
    fn add(&mut self, text: &str) {
        let remaining = DISPLAY_BYTES - self.text.len();
        let end = text.floor_char_boundary(remaining);
        self.limited |= end < text.len();
        self.text.push_str(&text[..end]);
    }

    fn value(&mut self, bytes: &[u8], limit: usize) {
        if bytes.is_empty() {
            self.add("\"\"");
            return;
        }
        let end = bytes.len().min(limit);
        let sample = &bytes[..end];
        self.limited |= end < bytes.len();
        let text = match std::str::from_utf8(sample) {
            Ok(text) => text,
            Err(error) if end < bytes.len() && error.error_len().is_none() => {
                // Redis string offsets count bytes, so a preview may end inside a character.
                std::str::from_utf8(&sample[..error.valid_up_to()]).unwrap_or_default()
            }
            Err(_) => {
                let mut hex = String::with_capacity(6 + sample.len() * 2);
                hex.push_str("Hex: ");
                for byte in sample {
                    let _ = write!(hex, "{byte:02x}");
                }
                self.add(&hex);
                return;
            }
        };
        for character in text.chars() {
            if character == '\\' || unsafe_control(character) {
                for escaped in character.escape_default() {
                    self.add(escaped.encode_utf8(&mut [0; 4]));
                }
            } else {
                self.add(character.encode_utf8(&mut [0; 4]));
            }
        }
    }

    fn items(&mut self, items: &[Vec<u8>]) {
        self.limited |= items.len() > PREVIEW_ITEMS;
        for item in items.iter().take(PREVIEW_ITEMS) {
            self.value(item, ITEM_BYTES);
            self.add("\n");
        }
    }

    fn pairs(&mut self, items: &[(Vec<u8>, Vec<u8>)], limit: usize, indent: &str, separator: &str) {
        self.limited |= items.len() > limit;
        for (name, value) in items.iter().take(limit) {
            self.add(indent);
            self.value(name, ITEM_BYTES);
            self.add(separator);
            self.value(value, ITEM_BYTES);
            self.add("\n");
        }
    }
}

fn read_error(error: RedisError) -> ReadIssue {
    if error.code() == Some("WRONGTYPE") {
        ReadIssue::KeyTypeChanged
    } else {
        ReadIssue::Catalog(redis_issue(error))
    }
}

#[cfg(test)]
mod tests {
    use super::super::read::ReadJob;
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn production_rejects_all_key_listing_before_connecting() {
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Redis);
        draft.live = true;
        draft.session.environment = Environment::Production;
        let auth = Arc::new(Credentials::new(String::new(), String::new()));
        let runtime = super::super::runtime().unwrap();
        for (prefix, cursor) in [("", 0), ("orders:", 0), ("orders:", 20)] {
            assert_eq!(
                ReadJob::keys(draft.clone(), auth.clone(), prefix.into(), cursor).err(),
                Some(ReadIssue::KeyListingDisabled)
            );
            assert_eq!(
                runtime
                    .block_on(scan(&draft, &auth, prefix.into(), cursor))
                    .err(),
                Some(ReadIssue::KeyListingDisabled)
            );
        }
    }

    #[test]
    fn production_exact_key_reads_hide_metadata_when_access_is_incomplete() {
        super::super::runtime().unwrap().block_on(async {
            let key = "fixture:*";
            let metadata = redis::pipe()
                .cmd("TYPE")
                .arg(key)
                .cmd("PTTL")
                .arg(key)
                .get_packed_pipeline();
            let read = redis::cmd("GETRANGE")
                .arg(key)
                .arg(0)
                .arg(STRING_BYTES)
                .get_packed_command();
            let found = (metadata.as_slice(), "+string\r\n:-1\r\n");
            let missing = (metadata.as_slice(), "+none\r\n:-2\r\n");
            let denied = (metadata.as_slice(), "-NOPERM denied\r\n-NOPERM denied\r\n");
            let readable = (read.as_slice(), "$2\r\nok\r\n");
            let unreadable = (read.as_slice(), "-NOPERM denied\r\n");
            for (exchanges, accessible) in [
                (vec![found, readable, found], true),
                (vec![missing], false),
                (vec![denied], false),
                (vec![found, unreadable], false),
                (vec![found, readable, denied], false),
            ] {
                let (client, mut server) = tokio::io::duplex(1024);
                let options = redis::RedisConnectionInfo::default().set_skip_set_lib_name();
                let (mut connection, driver) = MultiplexedConnection::new_with_config(
                    &options,
                    client,
                    redis::AsyncConnectionConfig::new(),
                )
                .await
                .unwrap();
                let driver = tokio::spawn(driver);
                let fixture = async {
                    for (expected, reply) in exchanges {
                        let mut command = vec![0; expected.len()];
                        server.read_exact(&mut command).await.unwrap();
                        assert_eq!(command, expected);
                        server.write_all(reply.as_bytes()).await.unwrap();
                    }
                };
                let operation = async {
                    let result = inspect_key(&mut connection, key, Environment::Production).await;
                    if accessible {
                        let record = result.unwrap();
                        assert_eq!(record.kind, "string");
                        assert_eq!(record.ttl, KeyTtl::Persistent);
                        assert_eq!(record.value.unwrap().text, "ok");
                    } else {
                        assert_eq!(result.unwrap_err(), ReadIssue::KeyUnavailable);
                    }
                };
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    futures_util::future::join(fixture, operation),
                )
                .await
                .unwrap();
                driver.abort();
            }
        });
    }

    #[test]
    fn redis_pattern_matches_the_literal_prefix() {
        assert_eq!(scan_pattern(""), Ok("*".into()));
        assert_eq!(
            scan_pattern(r" orders[*]?\"),
            Ok(r" orders\[\*\]\?\\*".into())
        );
        assert_eq!(scan_pattern("a\nb"), Err(ReadIssue::InvalidKeyPrefix));
        assert_eq!(scan_pattern("a\u{202e}"), Err(ReadIssue::InvalidKeyPrefix));
        assert_eq!(
            scan_pattern(&"a".repeat(MAX_NAME_BYTES + 1)),
            Err(ReadIssue::InvalidKeyPrefix)
        );
    }

    #[test]
    fn redis_preview_keeps_unicode_boundaries_and_shows_binary_and_controls() {
        let mut preview = ValuePreview::default();
        preview.value("aéb".as_bytes(), 2);
        assert_eq!(preview.text, "a");
        assert!(preview.limited);

        let mut preview = ValuePreview::default();
        preview.value(b"\xff\x00", 128);
        assert_eq!(preview.text, "Hex: ff00");
        assert!(!preview.limited);

        let mut preview = ValuePreview::default();
        preview.value("a\nb\u{202e}字".as_bytes(), 128);
        assert_eq!(preview.text, r"a\nb\u{202e}字");
        assert!(!preview.limited);
    }

    #[test]
    fn rendered_redis_collection_preview_has_item_and_text_limits() {
        let mut preview = ValuePreview::default();
        preview.items(&vec![b"value".to_vec(); PREVIEW_ITEMS + 3]);
        assert_eq!(preview.text.lines().count(), PREVIEW_ITEMS);
        assert!(preview.limited);

        let mut preview = ValuePreview::default();
        preview.add(&"a".repeat(DISPLAY_BYTES - 1));
        preview.add("²");
        assert_eq!(preview.text.len(), DISPLAY_BYTES - 1);
        assert!(preview.limited);
    }

    #[test]
    #[ignore = "requires an explicitly provisioned disposable Redis TLS fixture"]
    fn redis_browse_reads_real_keys_and_respects_literal_prefixes() {
        use crate::desktop::profile::Field;
        use std::path::PathBuf;

        let fixture = std::env::var_os("DATASTUDIO_NOSQL_FIXTURE")
            .map(PathBuf::from)
            .expect("fixture directory");
        let password = std::fs::read_to_string(fixture.join("input/qa-password.txt"))
            .expect("fixture password");
        let auth = Credentials::new("browse_reader".into(), password.trim_end().to_owned());
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Redis);
        draft.live = true;
        draft.set(Field::Host, "localhost".into());
        draft.set(Field::Port, "44918".into());
        draft
            .set_sample_ca(fixture.join("input/qa-ca.pem").to_str())
            .expect("fixture certificate");

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let page = scan(&draft, &auth, "test*".into(), 0)
                    .await
                    .expect("literal key prefix scan");
                assert_eq!(page.keys, ["test*literal"]);

                let mut cursor = 0;
                let mut seen = BTreeSet::new();
                let mut pages = 0;
                for _ in 0..32 {
                    let page = scan(&draft, &auth, "item:".into(), cursor)
                        .await
                        .expect("resumable scan");
                    assert!(!page.limited);
                    assert!(page.keys.iter().all(|key| key.starts_with("item:")));
                    seen.extend(page.keys);
                    pages += 1;
                    let Some(next) = page.next_cursor else { break };
                    cursor = next;
                }
                assert!(pages > 1);
                assert_eq!(seen.len(), 150);

                for (key, kind) in [
                    ("orders:recent", "string"),
                    ("orders:queue", "list"),
                    ("orders:details", "hash"),
                    ("inventory:tags", "set"),
                    ("inventory:ranking", "zset"),
                    ("events:audit", "stream"),
                ] {
                    let record = inspect(&draft, &auth, key.into())
                        .await
                        .expect("key metadata");
                    assert_eq!(record.kind, kind);
                    if key == "orders:recent" {
                        assert!(matches!(record.ttl, KeyTtl::Milliseconds(1..)));
                    } else {
                        assert_eq!(record.ttl, KeyTtl::Persistent);
                    }
                    assert!(!record.value.expect("key preview").text.is_empty());
                }

                assert!(matches!(
                    inspect(&draft, &auth, "not-present".into()).await,
                    Err(ReadIssue::MissingKey)
                ));
            });
    }
}
