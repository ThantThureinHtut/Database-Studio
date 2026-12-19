use crate::desktop::{chrome::ExplorerIcon, profile::Engine};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(in crate::desktop::workbench) enum Category {
    Data,
    Views,
    MaterializedViews,
    Routines,
    Sequences,
    Types,
    Triggers,
    Events,
    Indexes,
    Extensions,
    UsersAndRoles,
    Tablespaces,
    Assemblies,
    Filegroups,
    DatabasePrincipals,
    Collations,
    LinkedServers,
    ServerPrincipals,
    SqliteCollations,
    Modules,
    SqliteRoutines,
}

impl Category {
    pub(super) const COUNT: usize = Self::SqliteRoutines as usize + 1;
    pub(super) const MAX_ITEMS: usize = 3;

    pub(super) fn namespace(engine: Engine) -> &'static [Self] {
        use Category::*;
        match engine {
            Engine::Postgres => &[Data, Views, MaterializedViews, Routines, Sequences, Types],
            Engine::Mysql => &[Data, Views, Routines, Triggers, Events],
            Engine::SqlServer => &[Data, Views, Routines, Sequences, Types],
            Engine::Sqlite => &[Data, Views, Indexes, Triggers],
            Engine::Mongo => &[Data, Views],
            Engine::Redis => &[Data],
        }
    }

    pub(super) fn database(engine: Engine) -> &'static [Self] {
        match engine {
            Engine::Postgres => &[Self::Extensions],
            Engine::SqlServer => &[Self::Assemblies, Self::Filegroups, Self::DatabasePrincipals],
            _ => &[],
        }
    }

    pub(super) fn server(engine: Engine) -> &'static [Self] {
        match engine {
            Engine::Postgres => &[Self::UsersAndRoles, Self::Tablespaces],
            Engine::Mysql => &[Self::UsersAndRoles],
            Engine::Sqlite => &[Self::SqliteCollations, Self::Modules, Self::SqliteRoutines],
            Engine::SqlServer => &[
                Self::Collations,
                Self::LinkedServers,
                Self::ServerPrincipals,
            ],
            _ => &[],
        }
    }

    pub(super) fn name(self, engine: Engine) -> &'static str {
        match self {
            Self::Data => match engine {
                Engine::Mongo => "Collections",
                Engine::Redis => "Keys",
                _ => "Tables",
            },
            Self::Views => "Views",
            Self::MaterializedViews => "Materialized Views",
            Self::Routines | Self::SqliteRoutines => "Routines",
            Self::Modules => "Modules",
            Self::Sequences => "Sequences",
            Self::Types => "Types",
            Self::Triggers => "Triggers",
            Self::Events => "Events",
            Self::Indexes => "Indexes",
            Self::Extensions => "Extensions",
            Self::UsersAndRoles => "Users and Roles",
            Self::Tablespaces => "Tablespaces",
            Self::Assemblies => "Assemblies",
            Self::Filegroups => "Filegroups",
            Self::DatabasePrincipals => "Database Principals",
            Self::Collations | Self::SqliteCollations => "Collations",
            Self::LinkedServers => "Linked Servers",
            Self::ServerPrincipals => "Server Principals",
        }
    }

    pub(super) fn is_server(self) -> bool {
        matches!(
            self,
            Self::UsersAndRoles
                | Self::Tablespaces
                | Self::Collations
                | Self::LinkedServers
                | Self::ServerPrincipals
                | Self::SqliteCollations
                | Self::Modules
                | Self::SqliteRoutines
        )
    }

    pub(super) fn is_database(self) -> bool {
        matches!(
            self,
            Self::Extensions | Self::Assemblies | Self::Filegroups | Self::DatabasePrincipals
        )
    }

    // Static examples for the offline catalog only.
    pub(super) fn items(self) -> &'static [&'static str] {
        match self {
            Self::Extensions => &["plpgsql"],
            Self::Assemblies => &["Demo.Types"],
            Self::Filegroups => &["PRIMARY", "ReportingData"],
            Self::DatabasePrincipals => &["dbo", "db_datareader", "db_datawriter"],
            Self::SqliteCollations => &["BINARY", "NOCASE", "RTRIM"],
            Self::Modules => &["fts5", "rtree"],
            Self::SqliteRoutines => &["abs", "count", "length"],
            Self::Collations => &["French_CI_AS", "Japanese_CI_AS"],
            Self::LinkedServers => &["ReportingLink"],
            Self::ServerPrincipals => &["public", "securityadmin"],
            _ => &[],
        }
    }

    pub(super) fn item_icon(self) -> Option<ExplorerIcon> {
        Some(match self {
            Self::Extensions | Self::Assemblies => ExplorerIcon::Ddl,
            Self::Filegroups => ExplorerIcon::Filegroup,
            Self::DatabasePrincipals | Self::ServerPrincipals => ExplorerIcon::Principal,
            Self::Collations | Self::SqliteCollations => ExplorerIcon::Collation,
            Self::Modules | Self::SqliteRoutines => ExplorerIcon::Ddl,
            Self::LinkedServers => ExplorerIcon::Collection,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assemblies_filegroups_and_principals_use_their_own_artwork() {
        assert_eq!(Category::Assemblies.item_icon(), Some(ExplorerIcon::Ddl));
        assert_eq!(
            Category::Filegroups.item_icon(),
            Some(ExplorerIcon::Filegroup)
        );
        assert_eq!(
            Category::Collations.item_icon(),
            Some(ExplorerIcon::Collation)
        );
        assert_eq!(
            Category::DatabasePrincipals.item_icon(),
            Some(ExplorerIcon::Principal)
        );
        assert_eq!(
            Category::ServerPrincipals.item_icon(),
            Some(ExplorerIcon::Principal)
        );
    }
}
