//! cloud-sidebar: OneDrive and Nextcloud in the Nautilus sidebar, as a
//! D-Bus activated user service.

/// Must match the [org.freedesktop.CloudProviders] group of the desktop
/// entry and the unit's BusName.
const BUS_NAME: &str = "io.github.maxgreene123.CloudSidebar";
const OBJECT_PATH: &str = "/io/github/maxgreene123/CloudSidebar";

fn main() -> glib::ExitCode {
    cloud_sidebar::run(BUS_NAME, OBJECT_PATH)
}
