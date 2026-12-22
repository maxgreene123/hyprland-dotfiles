//! The two exporters of libcloudproviders. Nautilus reads providers with
//! the same library, and the Nextcloud client exports with it, so going
//! through it keeps the objects, properties and signals on the bus the
//! ones consumers expect.

use std::ffi::{c_char, c_int};

use gio::prelude::*;
use glib::translate::*;

/// Both exporters are final types whose fields nothing here reads, so their
/// instances pass as plain GObjects.
type Instance = glib::gobject_ffi::GObject;

unsafe extern "C" {
    safe fn cloud_providers_provider_exporter_get_type() -> glib::ffi::GType;
    fn cloud_providers_provider_exporter_new(
        bus: *mut gio::ffi::GDBusConnection,
        bus_name: *const c_char,
        bus_path: *const c_char,
    ) -> *mut Instance;
    fn cloud_providers_provider_exporter_set_name(provider: *mut Instance, name: *const c_char);
    fn cloud_providers_provider_exporter_remove_account(
        provider: *mut Instance,
        account: *mut Instance,
    );

    safe fn cloud_providers_account_exporter_get_type() -> glib::ffi::GType;
    fn cloud_providers_account_exporter_new(
        provider: *mut Instance,
        bus_name: *const c_char,
    ) -> *mut Instance;
    fn cloud_providers_account_exporter_set_name(account: *mut Instance, name: *const c_char);
    fn cloud_providers_account_exporter_set_path(account: *mut Instance, path: *const c_char);
    fn cloud_providers_account_exporter_set_status(account: *mut Instance, status: c_int);
    fn cloud_providers_account_exporter_set_status_details(
        account: *mut Instance,
        details: *const c_char,
    );
    fn cloud_providers_account_exporter_set_icon(
        account: *mut Instance,
        icon: *mut gio::ffi::GIcon,
    );
    fn cloud_providers_account_exporter_set_menu_model(
        account: *mut Instance,
        menu: *mut gio::ffi::GMenuModel,
    );
    fn cloud_providers_account_exporter_set_action_group(
        account: *mut Instance,
        actions: *mut gio::ffi::GActionGroup,
    );
}

/// `CloudProvidersAccountStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Invalid = 0,
    Idle = 1,
    Syncing = 2,
    Error = 3,
}

glib::wrapper! {
    /// An ObjectManager at its path, with the provider object at
    /// `<path>/Provider` and each account at `<path>/<account>`.
    pub struct ProviderExporter(Object<Instance>);

    match fn {
        type_ => || cloud_providers_provider_exporter_get_type(),
    }
}

impl ProviderExporter {
    pub fn new(bus: &gio::DBusConnection, bus_name: &str, path: &str) -> Self {
        unsafe {
            from_glib_full(cloud_providers_provider_exporter_new(
                bus.to_glib_none().0,
                bus_name.to_glib_none().0,
                path.to_glib_none().0,
            ))
        }
    }

    pub fn set_name(&self, name: &str) {
        unsafe { cloud_providers_provider_exporter_set_name(self.as_ptr(), name.to_glib_none().0) }
    }

    /// Unexports the account. Its menu and actions go when it is dropped.
    pub fn remove_account(&self, account: &AccountExporter) {
        unsafe { cloud_providers_provider_exporter_remove_account(self.as_ptr(), account.as_ptr()) }
    }
}

glib::wrapper! {
    /// One account, with its menu model and action group exported at its
    /// object path.
    pub struct AccountExporter(Object<Instance>);

    match fn {
        type_ => || cloud_providers_account_exporter_get_type(),
    }
}

impl AccountExporter {
    /// Exports a new account at `<provider path>/<id>`.
    pub fn new(provider: &ProviderExporter, id: &str) -> Self {
        unsafe {
            from_glib_full(cloud_providers_account_exporter_new(
                provider.as_ptr(),
                id.to_glib_none().0,
            ))
        }
    }

    pub fn set_name(&self, name: &str) {
        unsafe { cloud_providers_account_exporter_set_name(self.as_ptr(), name.to_glib_none().0) }
    }

    pub fn set_path(&self, path: &str) {
        unsafe { cloud_providers_account_exporter_set_path(self.as_ptr(), path.to_glib_none().0) }
    }

    /// A raw `CloudProvidersAccountStatus`: a mirrored account passes on
    /// whatever its client sent, and GObject rejects values out of range.
    pub fn set_status(&self, status: i32) {
        unsafe { cloud_providers_account_exporter_set_status(self.as_ptr(), status) }
    }

    pub fn set_status_details(&self, details: &str) {
        unsafe {
            cloud_providers_account_exporter_set_status_details(
                self.as_ptr(),
                details.to_glib_none().0,
            )
        }
    }

    pub fn set_icon(&self, icon: &impl IsA<gio::Icon>) {
        unsafe {
            cloud_providers_account_exporter_set_icon(self.as_ptr(), icon.as_ref().to_glib_none().0)
        }
    }

    /// Once per account.
    pub fn set_menu_model(&self, menu: &impl IsA<gio::MenuModel>) {
        unsafe {
            cloud_providers_account_exporter_set_menu_model(
                self.as_ptr(),
                menu.as_ref().to_glib_none().0,
            )
        }
    }

    /// Once per account. Consumers add the group under the `cloudprovider`
    /// prefix, so menu items name their actions `cloudprovider.<name>`.
    pub fn set_action_group(&self, actions: &impl IsA<gio::ActionGroup>) {
        unsafe {
            cloud_providers_account_exporter_set_action_group(
                self.as_ptr(),
                actions.as_ref().to_glib_none().0,
            )
        }
    }
}
