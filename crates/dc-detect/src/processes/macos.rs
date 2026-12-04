use super::{MAX_PROCESSES, Process};
use core_foundation::{base::CFType, dictionary::CFDictionary, number::CFNumber, string::CFString};
use core_graphics::{
    geometry::CGRect,
    window::{
        copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
        kCGWindowListOptionOnScreenOnly,
    },
};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use std::{collections::HashSet, path::Path, time::Duration};

pub fn running_processes() -> std::io::Result<Vec<Process>> {
    Ok(autoreleasepool(|_| {
        NSWorkspace::sharedWorkspace()
            .runningApplications()
            .to_vec()
            .into_iter()
            .take(MAX_PROCESSES)
            .filter_map(|app| {
                let pid = u32::try_from(app.processIdentifier())
                    .ok()
                    .filter(|&pid| pid != 0)?;
                let path = app.executableURL()?.path()?.to_string();
                let name = Path::new(&path).file_name()?.to_str()?.to_owned();
                Some(Process {
                    pid,
                    name,
                    path,
                    cmdline: None,
                    elevated: false,
                })
            })
            .collect()
    }))
}

pub fn foreground_pid() -> Option<u32> {
    autoreleasepool(|_| {
        u32::try_from(
            NSWorkspace::sharedWorkspace()
                .frontmostApplication()?
                .processIdentifier(),
        )
        .ok()
        .filter(|&pid| pid != 0)
    })
}

pub fn process_age(pid: u32) -> Option<Duration> {
    autoreleasepool(|_| {
        let app =
            NSRunningApplication::runningApplicationWithProcessIdentifier(pid.try_into().ok()?)?;
        Duration::try_from_secs_f64(-app.launchDate()?.timeIntervalSinceNow()).ok()
    })
}

/// Window owners and dimensions are available without screen recording access.
fn windows() -> Vec<(u32, u64, u64)> {
    let Some(windows) = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return Vec::new();
    };
    let owner = CFString::from_static_string("kCGWindowOwnerPID");
    let id = CFString::from_static_string("kCGWindowNumber");
    let layer = CFString::from_static_string("kCGWindowLayer");
    let bounds = CFString::from_static_string("kCGWindowBounds");
    windows
        .iter()
        .take(MAX_PROCESSES)
        .filter_map(|entry| {
            // The array owns each reference for the duration of the iteration.
            use core_foundation::base::TCFType;
            let entry = unsafe { CFType::wrap_under_get_rule(*entry) };
            let dictionary = entry.downcast::<CFDictionary>()?;
            let get = |key: &CFString| {
                dictionary
                    .find(key.as_concrete_TypeRef().cast())
                    .map(|value| {
                        // Quartz window metadata dictionaries contain CF objects for all fields.
                        unsafe { CFType::wrap_under_get_rule(*value) }
                    })
            };
            let number = |key: &CFString| get(key)?.downcast::<CFNumber>()?.to_i64();
            if number(&layer)? != 0 {
                return None;
            }
            let rect =
                CGRect::from_dict_representation(&get(&bounds)?.downcast::<CFDictionary>()?)?;
            if rect.size.width < 160.0 || rect.size.height < 90.0 {
                return None;
            }
            let area = (rect.size.width * rect.size.height) as u64;
            Some((
                number(&owner)?.try_into().ok()?,
                number(&id)?.try_into().ok()?,
                area,
            ))
        })
        .collect()
}

pub fn visible_window_pids() -> HashSet<u32> {
    windows().into_iter().map(|(pid, _, _)| pid).collect()
}

pub fn main_window(pid: u32) -> Option<u64> {
    windows()
        .into_iter()
        .filter(|&(owner, _, _)| owner == pid)
        .max_by_key(|&(_, _, area)| area)
        .map(|(_, id, _)| id)
}

pub fn is_process_elevated(_pid: u32) -> bool {
    false
}

pub fn is_current_process_elevated() -> bool {
    false
}

/// Steam only reports running App IDs through Windows' registry on this platform, so nothing is found here.
pub fn steam_running_app_ids() -> Vec<u32> {
    Vec::new()
}

/// Window titles need a native enumeration this module does not do, so the Steam title match never fires here.
pub fn window_titles_by_pid() -> std::collections::HashMap<u32, String> {
    std::collections::HashMap::new()
}
