//! Read only catalog metadata. A disclosure never opens the data tab or reads records.
use super::{
    Engine, JobKind, Object, ProfileDraft, ReadIssue, ReadJob, ReadSession, server_engine,
    sqlite_read,
};
use crate::desktop::live_catalog::{Kind, relational};
use futures_util::TryStreamExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Column,
    Required,
    Primary,
    Key,
    Foreign,
    Index,
    Default,
}
#[derive(Debug)]
pub struct Detail {
    pub role: Role,
    pub name: String,
    pub hint: String,
}

#[derive(Default, Debug)]
pub struct Details {
    pub items: Vec<Detail>,
    bytes: usize,
}

impl Details {
    pub fn push(&mut self, role: Role, name: String, hint: String) -> Result<(), ReadIssue> {
        self.bytes += name.len() + hint.len();
        if self.items.len() >= 512 || self.bytes > 128 * 1024 {
            return Err(ReadIssue::TooLarge);
        }
        let clean = |s: String| {
            s.chars()
                .map(|c| {
                    if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    {
                        ' '
                    } else {
                        c
                    }
                })
                .collect()
        };
        self.items.push(Detail {
            role,
            name: clean(name),
            hint: clean(hint),
        });
        Ok(())
    }
    fn row(&mut self, (tag, name, hint): (String, String, String)) -> Result<(), ReadIssue> {
        let role = match tag.as_str() {
            "column" => Role::Column,
            "required" => Role::Required,
            "primary" => Role::Primary,
            "key" => Role::Key,
            "foreign" => Role::Foreign,
            "index" => Role::Index,
            "default" => Role::Default,
            _ => return Err(ReadIssue::Unavailable),
        };
        self.push(role, name, hint)
    }
}

impl ReadJob<Details> {
    pub fn details(
        draft: ProfileDraft,
        session: ReadSession,
        object: Object,
    ) -> Result<Self, ReadIssue> {
        if object.kind != Kind::Table || !draft.live || draft.ssh || draft.url_mode {
            return Err(ReadIssue::UnsupportedObject);
        }
        match session {
            ReadSession::Sqlite(identity)
                if object.namespace == "main" && draft.engine == Engine::Sqlite =>
            {
                Ok(Self {
                    task: JobKind::Sqlite(sqlite_read::ReadJob::details(
                        draft,
                        identity,
                        object.name,
                    )?),
                })
            }
            ReadSession::Sqlite(_) => Err(ReadIssue::UnsupportedObject),
            ReadSession::Server(auth) => {
                let engine = server_engine(&draft)?;
                Self::server(async move {
                    let mut result = Details::default();
                    let failed = |_| ReadIssue::Unavailable;
                    type Row = (String, String, String);
                    match engine {
                        Engine::SqlServer => {
                            let mut conn = relational::connect_sql_server(&draft, &auth)
                                .await
                                .map_err(ReadIssue::Catalog)?;
                            let mut rows = conn
                                .query(
                                    include_str!("details_mssql.sql"),
                                    &[&object.namespace, &object.name],
                                )
                                .await
                                .map_err(failed)?
                                .into_row_stream();
                            while let Some(row) = rows.try_next().await.map_err(failed)? {
                                let field = |i| {
                                    row.try_get::<&str, _>(i)
                                        .map_err(failed)?
                                        .map(str::to_owned)
                                        .ok_or(ReadIssue::Unavailable)
                                };
                                result.row((field(0)?, field(1)?, field(2)?))?;
                            }
                        }
                        Engine::Postgres => {
                            let mut conn = relational::connect_postgres(&draft, &auth)
                                .await
                                .map_err(ReadIssue::Catalog)?;
                            ::sqlx::query("SET search_path TO pg_catalog")
                                .execute(&mut conn)
                                .await
                                .map_err(|_| ReadIssue::Unavailable)?;
                            let mut rows =
                                ::sqlx::query_as::<_, Row>(include_str!("details_pg.sql"))
                                    .bind(object.namespace)
                                    .bind(object.name)
                                    .fetch(&mut conn);
                            while let Some(row) =
                                rows.try_next().await.map_err(|_| ReadIssue::Unavailable)?
                            {
                                result.row(row)?;
                            }
                        }
                        Engine::Mysql => {
                            let mut conn = relational::connect_mysql(&draft, &auth)
                                .await
                                .map_err(ReadIssue::Catalog)?;
                            let mut rows =
                                ::sqlx::query_as::<_, Row>(include_str!("details_mysql.sql"))
                                    .bind(object.namespace)
                                    .bind(object.name)
                                    .fetch(&mut conn);
                            while let Some(row) =
                                rows.try_next().await.map_err(|_| ReadIssue::Unavailable)?
                            {
                                result.row(row)?;
                            }
                        }
                        _ => return Err(ReadIssue::UnsupportedObject),
                    }
                    if result.items.is_empty() {
                        return Err(ReadIssue::MissingObject);
                    }
                    Ok(result)
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bound_and_sanitize_untrusted_details() {
        let mut data = Details::default();
        assert!(data.row(("bad".into(), "name".into(), "".into())).is_err());
        data.row(("primary".into(), "id".into(), "int\n\u{202e}".into()))
            .unwrap();
        assert_eq!(data.items[0].hint, "int  ");
        for _ in 1..512 {
            data.push(Role::Column, "col".into(), "".into()).unwrap();
        }
        assert!(data.push(Role::Column, "extra".into(), "".into()).is_err());
        assert!(
            Details::default()
                .push(Role::Column, "x".into(), "a".repeat(131072))
                .is_err()
        );
    }
}
