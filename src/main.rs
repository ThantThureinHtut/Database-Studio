mod desktop;

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        desktop::assistant::serve();
        return;
    }
    desktop::launch();
}
