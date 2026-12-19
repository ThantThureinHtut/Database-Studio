//! Optional launcher for the disposable Explorer workspace. The normal app
//! has no startup login. The sample accepts only its own two local profiles.
use super::*;
use crate::desktop::profile::{Environment, ProfileDraft};
use std::{
    io::{IsTerminal, Read},
    path::Path,
};
use zeroize::Zeroizing;

fn sample_target(sql: &ProfileDraft, sqlite: &ProfileDraft, root: &Path, port: u16) -> bool {
    root.is_absolute()
        && port > 1024
        && [sql, sqlite].iter().all(|d| {
            d.live
                && !d.ssh
                && !d.url_mode
                && d.session.environment == Environment::Local
                && d.is_read_only()
        })
        && sql.engine == Engine::SqlServer
        && sql.value(Field::Host) == "127.0.0.1"
        && sql.value(Field::Port) == port.to_string()
        && sql.value(Field::Database) == "Nov2026Db"
        && sql
            .sample_ca_path()
            .map(Path::new)
            .is_some_and(|ca| ca == root.join("ca.pem"))
        && sqlite.engine == Engine::Sqlite
        && Path::new(sqlite.value(Field::File)) == root.join("Store.sqlite")
}

impl Workbench {
    pub(in crate::desktop::workbench) fn connect_explorer_sample(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(port) = std::env::var("DATASTUDIO_SAMPLE_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
        else {
            return;
        };
        let Some(session) = std::env::var_os("DATASTUDIO_SESSION_FILE") else {
            return;
        };
        let Some(root) = Path::new(&session).parent() else {
            return;
        };
        let [sqlite, sql] = self.profiles.as_mut_slice() else {
            return;
        };
        if !sample_target(&sql.draft, &sqlite.draft, root, port) || std::io::stdin().is_terminal() {
            return;
        }
        // The launcher writes a fresh, fixed length, read-only login into
        // an anonymous pipe. No passwords in the session or process arguments.
        let mut bytes = Zeroizing::new([0u8; 27]);
        if std::io::stdin().read_exact(bytes.as_mut()).is_err()
            || !bytes.starts_with(b"Pr!")
            || !bytes[3..].iter().all(u8::is_ascii_hexdigit)
        {
            return;
        }
        let Ok(password) = std::str::from_utf8(bytes.as_ref()) else {
            return;
        };
        let credentials = Credentials::new("preview".into(), password.to_owned());
        sql.explorer.live.attached = vec!["master".into(), "DbTest".into()];
        sql.explorer.expanded[Folder::ServerObjects.index()] = true;
        self.connect_live_catalog(
            0,
            Credentials::new(String::new(), String::new()),
            window,
            cx,
        );
        // Keep all three SQL Server branches in sight on smaller screens.
        self.profiles[0].explorer.expanded[Folder::Profile.index()] = false;
        self.load_live_catalog(1, Arc::new(credentials), false, None, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn preview_cannot_redirect_login_or_change_profiles() {
        let root = std::env::temp_dir().join("sample");
        let mut sql = ProfileDraft::default();
        sql.select_engine(Engine::SqlServer);
        sql.live = true;
        sql.session.local_read_only = true;
        sql.set(Field::Database, "Nov2026Db".into());
        sql.set(Field::Host, "127.0.0.1".into());
        sql.set(Field::Port, "54321".into());
        sql.set_sample_ca(root.join("ca.pem").to_str()).unwrap();
        let mut db = sql.clone();
        db.select_engine(Engine::Sqlite);
        db.set(
            Field::File,
            root.join("Store.sqlite").to_string_lossy().into_owned(),
        );
        assert!(sample_target(&sql, &db, &root, 54321));
        assert!(!sample_target(&sql, &db, &root, 12345));
        assert!(!sample_target(&sql, &db, &root.join("wrong"), 54321));
        sql.session.environment = Environment::Production;
        assert!(!sample_target(&sql, &db, &root, 54321));
        sql.session.environment = Environment::Local;
        sql.set(Field::Host, "example.test".into());
        assert!(!sample_target(&sql, &db, &root, 54321));
    }
}
