//! The service under another bus name and path, to run next to the
//! installed one and compare them: `cargo run --example side_by_side`.
//! Nautilus does not show it: no desktop entry names it.

fn main() -> glib::ExitCode {
    cloud_sidebar::run(
        "io.github.maxgreene123.CloudSidebarSideBySide",
        "/io/github/maxgreene123/CloudSidebarSideBySide",
    )
}
