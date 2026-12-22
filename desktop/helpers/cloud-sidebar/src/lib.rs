//! Shows OneDrive and Nextcloud in the Nautilus sidebar through the
//! CloudProviders D-Bus API.
//!
//! The Nextcloud client names its entry after its folder's path from home
//! ("Documents/Nextcloud"). A decoy desktop entry hides that entry, and this
//! service mirrors it under the folder's own name.

mod cloudproviders;
mod mirror;
mod onedrive;
mod status;

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use cloudproviders::ProviderExporter;
use mirror::Mirror;
use onedrive::OneDrive;

const NEXTCLOUD: &str = "com.nextcloudgmbh.Nextcloud";
const NEXTCLOUD_PATH: &str = "/com/nextcloudgmbh/Nextcloud";

/// How long a burst of signals or file events is collected before acting.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// A blocking call not answered by then is given up: Nautilus gets no
/// answers meanwhile.
const TIMEOUT_MS: i32 = 2_000;

/// Owns `bus_name` on the session bus and exports the provider at
/// `object_path` (a valid object path) until the name is lost, then
/// returns failure.
pub fn run(bus_name: &str, object_path: &str) -> glib::ExitCode {
    let config = status::config_dir();
    let main_loop = glib::MainLoop::new(None, false);
    // Kept until exit: a dropped exporter unexports its objects.
    let parts = RefCell::new(None::<(ProviderExporter, Rc<OneDrive>, Rc<Mirror>)>);
    let path = object_path.to_owned();
    let name = bus_name.to_owned();
    let lost = main_loop.clone();
    let _owner = gio::bus_own_name(
        gio::BusType::Session,
        bus_name,
        gio::BusNameOwnerFlags::NONE,
        move |bus, name| {
            let provider = ProviderExporter::new(&bus, name, &path);
            provider.set_name("Cloud sidebar");
            let onedrive = OneDrive::new(&bus, &provider, config.clone());
            let nextcloud = Mirror::new(&bus, &provider, NEXTCLOUD, NEXTCLOUD_PATH);
            parts.replace(Some((provider, onedrive, nextcloud)));
        },
        |_, _| (),
        move |_, _| {
            eprintln!("Lost the D-Bus name {name}");
            lost.quit();
        },
    );
    main_loop.run();
    glib::ExitCode::FAILURE
}

/// A callback that runs `f` on the object while it exists.
fn bind<T: 'static>(this: &Weak<T>, f: fn(&T)) -> impl Fn() + 'static {
    let this = this.clone();
    move || {
        if let Some(this) = this.upgrade() {
            f(&this);
        }
    }
}
