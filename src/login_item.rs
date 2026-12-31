//! Starting at login. The setting is kept by macOS and is also in System Settings → General → Login Items.

use objc2_service_management::{SMAppService, SMAppServiceStatus};

pub fn is_on() -> bool {
    status() == SMAppServiceStatus::Enabled
}

pub fn toggle() -> Result<(), String> {
    let app = unsafe { SMAppService::mainAppService() };
    let changed = match status() {
        SMAppServiceStatus::Enabled => unsafe { app.unregisterAndReturnError() },
        // Switched off in System Settings, and only there it can be switched on again.
        SMAppServiceStatus::RequiresApproval => {
            unsafe { SMAppService::openSystemSettingsLoginItems() };
            Ok(())
        }
        _ => unsafe { app.registerAndReturnError() },
    };
    changed.map_err(|e| e.localizedDescription().to_string())
}

fn status() -> SMAppServiceStatus {
    unsafe { SMAppService::mainAppService().status() }
}
