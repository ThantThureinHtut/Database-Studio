use super::{
    Credentials, Kind, MAX_NAME_BYTES, Object, check_direct_target, database,
    document::{mongo_client, mongo_issue},
    read::ReadIssue,
};
use crate::desktop::profile::{Engine, ProfileDraft};
use futures_util::TryStreamExt;
use mongodb::{
    Client,
    bson::{Bson, Document, doc, raw::RawDocumentBuf},
    error::{Error, ErrorKind},
};
use serde::{Deserializer as _, de};
use serde_json::Value;
use std::{fmt, io, time::Duration};

pub const PAGE_SIZE: usize = 20;
pub const MAX_PAGE: u32 = 499;
const MAX_FILTER_BYTES: usize = 4096;
const MAX_FILTER_FIELDS: usize = 12;
const MAX_FIELD_BYTES: usize = 128;
const MAX_PREVIEW_BYTES: usize = 8 * 1024;
const MAX_SERVER_TIME: Duration = Duration::from_secs(4);
const LARGE_DOCUMENT: &str = "This document is too large to preview.";
const UNAVAILABLE_DOCUMENT: &str = "This document could not be displayed as Extended JSON.";

pub(super) struct Filter(Document);

impl Filter {
    pub(super) fn parse(source: &str) -> Result<Self, ReadIssue> {
        if source.len() > MAX_FILTER_BYTES {
            return Err(ReadIssue::InvalidDocumentFilter);
        }
        if source.trim().is_empty() {
            return Ok(Self(Document::new()));
        }
        let mut json = serde_json::Deserializer::from_str(source);
        let filter = json
            .deserialize_map(FilterFields)
            .map_err(|_| ReadIssue::InvalidDocumentFilter)?;
        json.end().map_err(|_| ReadIssue::InvalidDocumentFilter)?;
        Ok(Self(filter))
    }
}

struct FilterFields;

impl<'de> de::Visitor<'de> for FilterFields {
    type Value = Document;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object of field names and scalar values")
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut filter = Document::new();
        while let Some(field) = map.next_key::<String>()? {
            if filter.len() >= MAX_FILTER_FIELDS
                || filter.contains_key(&field)
                || !valid_path(&field)
            {
                return Err(de::Error::custom("invalid filter field"));
            }
            let value = filter_value(map.next_value()?)
                .ok_or_else(|| de::Error::custom("invalid filter value"))?;
            filter.insert(field, doc! { "$eq": value });
        }
        Ok(filter)
    }
}

fn valid_path(path: &str) -> bool {
    path.len() <= MAX_FIELD_BYTES
        && !path.chars().any(char::is_control)
        && path
            .split('.')
            .all(|segment| !segment.is_empty() && !segment.starts_with('$'))
}

fn filter_value(value: Value) -> Option<Bson> {
    match value {
        Value::Null => Some(Bson::Null),
        Value::Bool(value) => Some(Bson::Boolean(value)),
        Value::String(value) => Some(Bson::String(value)),
        Value::Number(value) => {
            if let Some(number) = value.as_i64() {
                Some(i32::try_from(number).map_or(Bson::Int64(number), Bson::Int32))
            } else if value.is_f64() {
                value.as_f64().map(Bson::Double)
            } else {
                None
            }
        }
        Value::Array(_) | Value::Object(_) => None,
    }
}

#[derive(Debug)]
pub struct Page {
    pub documents: Vec<String>,
    pub has_more: bool,
}

pub(super) async fn page(
    draft: &ProfileDraft,
    auth: &Credentials,
    object: Object,
    filter: Filter,
    page: u32,
) -> Result<Page, ReadIssue> {
    check_direct_target(draft).map_err(ReadIssue::Catalog)?;
    let database_name = database(draft).map_err(ReadIssue::Catalog)?;
    if draft.engine != Engine::Mongo
        || object.namespace != database_name
        || !matches!(object.kind, Kind::Collection | Kind::View)
        || object.name.is_empty()
        || object.name.len() > MAX_NAME_BYTES
        || object.name.contains('\0')
    {
        return Err(ReadIssue::UnsupportedObject);
    }
    if page > MAX_PAGE {
        return Err(ReadIssue::TooLarge);
    }
    let client = mongo_client(draft, auth)
        .await
        .map_err(ReadIssue::Catalog)?;
    let result = find_documents(&client, database_name, &object.name, filter, page).await;
    client.shutdown().await;
    result
}

async fn find_documents(
    client: &Client,
    database: &str,
    collection: &str,
    filter: Filter,
    page: u32,
) -> Result<Page, ReadIssue> {
    let collection = client
        .database(database)
        .collection::<RawDocumentBuf>(collection);
    let mut cursor = collection
        .find(filter.0)
        .sort(doc! { "_id": 1 })
        .skip(u64::from(page) * PAGE_SIZE as u64)
        .limit((PAGE_SIZE + 1) as i64)
        .batch_size(4)
        .max_time(MAX_SERVER_TIME)
        .allow_disk_use(false)
        .await
        .map_err(read_issue)?;
    let mut documents = Vec::with_capacity(PAGE_SIZE);
    while let Some(document) = cursor.try_next().await.map_err(read_issue)? {
        if documents.len() == PAGE_SIZE {
            return Ok(Page {
                documents,
                has_more: true,
            });
        }
        documents.push(preview_document(document));
    }
    Ok(Page {
        documents,
        has_more: false,
    })
}

fn read_issue(error: Error) -> ReadIssue {
    match error.kind.as_ref() {
        ErrorKind::Command(error) if error.code == 26 => ReadIssue::MissingObject,
        ErrorKind::Command(error) if matches!(error.code, 50 | 262) => ReadIssue::Timeout,
        ErrorKind::Command(error) if error.code == 292 => ReadIssue::TooLarge,
        _ => ReadIssue::Catalog(mongo_issue(error)),
    }
}

fn preview_document(raw: RawDocumentBuf) -> String {
    if raw.as_bytes().len() > MAX_PREVIEW_BYTES {
        return LARGE_DOCUMENT.to_owned();
    }
    let Ok(doc) = raw.to_document() else {
        return UNAVAILABLE_DOCUMENT.to_owned();
    };
    let value = Bson::Document(doc).into_relaxed_extjson();
    let mut preview = PreviewBuffer(Vec::new());
    match serde_json::to_writer_pretty(&mut preview, &value) {
        Ok(()) => String::from_utf8(preview.0).unwrap_or_else(|_| UNAVAILABLE_DOCUMENT.to_owned()),
        Err(error) if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => {
            LARGE_DOCUMENT.to_owned()
        }
        Err(_) => UNAVAILABLE_DOCUMENT.to_owned(),
    }
}

struct PreviewBuffer(Vec<u8>);

impl io::Write for PreviewBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_PREVIEW_BYTES - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::profile::Field;
    use mongodb::bson::oid::ObjectId;

    #[test]
    fn filters_build_conjunctive_equality_with_typed_values() {
        assert!(Filter::parse("  ").unwrap().0.is_empty());
        assert!(Filter::parse("{}").unwrap().0.is_empty());
        assert_eq!(
            Filter::parse(
                r#"{"status":"open","buyer.id":123456789012,"count":4,"credit":1.5,"paid":false,"memo":null}"#,
            )
            .unwrap()
            .0,
            doc! {
                "status": { "$eq": "open" },
                "buyer.id": { "$eq": 123456789012i64 },
                "count": { "$eq": 4i32 },
                "credit": { "$eq": 1.5f64 },
                "paid": { "$eq": false },
                "memo": { "$eq": Bson::Null },
            }
        );
    }

    #[test]
    fn filter_rejects_operators_composite_values_and_ambiguous_fields() {
        for source in [
            r#"{"$expr":false}"#,
            r#"{"meta.$field":true}"#,
            r#"{"status":{"$gt":"open"}}"#,
            r#"{"status":["open"]}"#,
            r#"{"status":"open","status":"ready"}"#,
            r#"{"":false}"#,
            r#"{"nested..field":true}"#,
            r#"{"field\u0000name":true}"#,
            r#"{"credits":9223372036854775808}"#,
            r#"{"status":"open"} false"#,
            r#"[]"#,
        ] {
            assert!(matches!(
                Filter::parse(source),
                Err(ReadIssue::InvalidDocumentFilter)
            ));
        }
        assert!(matches!(
            Filter::parse(&" ".repeat(MAX_FILTER_BYTES + 1)),
            Err(ReadIssue::InvalidDocumentFilter)
        ));
        let fields = (0..=MAX_FILTER_FIELDS)
            .map(|index| (format!("field{index}"), Value::Bool(true)))
            .collect();
        assert!(matches!(
            Filter::parse(&Value::Object(fields).to_string()),
            Err(ReadIssue::InvalidDocumentFilter)
        ));
    }

    #[test]
    fn previews_keep_bson_types_and_bound_unicode_and_json_expansion() {
        let id = ObjectId::from_bytes([1; 12]);
        let record = doc! { "_id": id, "label": "订单", "nested": { "name": "\n\0" } };
        let formatted = preview_document(RawDocumentBuf::from_document(&record).unwrap());
        assert_eq!(
            serde_json::from_str::<Value>(&formatted).unwrap(),
            Bson::Document(record).into_relaxed_extjson()
        );

        let large = doc! { "label": "a".repeat(MAX_PREVIEW_BYTES) };
        assert_eq!(
            preview_document(RawDocumentBuf::from_document(&large).unwrap()),
            LARGE_DOCUMENT
        );
        let escaped = doc! { "label": "\0".repeat(MAX_PREVIEW_BYTES / 2) };
        let raw = RawDocumentBuf::from_document(&escaped).unwrap();
        assert!(raw.as_bytes().len() < MAX_PREVIEW_BYTES);
        assert_eq!(preview_document(raw), LARGE_DOCUMENT);
    }

    #[test]
    #[ignore = "requires the private disposable Kiri NoSQL fixture"]
    fn mongo_browse_pages_filters_and_reads_a_real_view_and_empty_collection() {
        let root = std::env::var_os("DATASTUDIO_NOSQL_FIXTURE")
            .map(std::path::PathBuf::from)
            .expect("disposable fixture directory");
        let password = std::fs::read_to_string(root.join("input/qa-password.txt"))
            .expect("fixture password file");
        let auth = Credentials::new("browse_reader".into(), password.trim().into());
        let mut draft = ProfileDraft::default();
        draft.select_engine(Engine::Mongo);
        draft.live = true;
        draft.set(Field::Host, "localhost".into());
        draft.set(Field::Port, "44917".into());
        draft.set(Field::Database, "browse_qa".into());
        draft
            .set_sample_ca(Some(root.join("input/qa-ca.pem").to_str().unwrap()))
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let fetch = |name: &str, kind, filter, offset| {
            runtime
                .block_on(page(
                    &draft,
                    &auth,
                    Object {
                        name: name.to_owned(),
                        namespace: "browse_qa".into(),
                        kind,
                    },
                    Filter::parse(filter).unwrap(),
                    offset,
                ))
                .expect("read the authorized fixture target")
        };
        let ids = |page: &Page| {
            page.documents
                .iter()
                .map(|text| {
                    serde_json::from_str::<Value>(text).unwrap()["_id"]
                        .as_i64()
                        .unwrap()
                })
                .collect::<Vec<_>>()
        };
        let first = fetch("orders", Kind::Collection, "", 0);
        assert!(first.has_more);
        assert_eq!(ids(&first), (1..=20).collect::<Vec<_>>());
        let next = fetch("orders", Kind::Collection, "", 1);
        assert!(!next.has_more);
        assert_eq!(ids(&next), (21..=25).collect::<Vec<_>>());
        let ready = fetch("orders", Kind::Collection, r#"{"status":"ready"}"#, 0);
        assert_eq!(ids(&ready), (2..=24).step_by(2).collect::<Vec<_>>());
        let view = fetch("order_view", Kind::View, "", 0);
        assert_eq!(ids(&view), ids(&ready));
        let empty = fetch("empty_orders", Kind::Collection, "", 0);
        assert!(empty.documents.is_empty() && !empty.has_more);
    }
}
