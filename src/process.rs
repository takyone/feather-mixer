use std::collections::BTreeMap;
use std::path::Path;

use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};

use crate::coreaudio::{self, AudioObjectID};

#[derive(Debug, Clone)]
pub struct AudioApp {
    /// Stable identifier (usually Bundle ID, fallback to process name).
    pub key: String,
    /// Human-readable application name.
    pub name: String,
    /// Representative PID (for loading app icon via NSRunningApplication).
    pub pid: i32,
    /// All Core Audio process object IDs belonging to this app (including helpers).
    pub process_object_ids: Vec<AudioObjectID>,
    /// Whether any process in this group is actively outputting audio.
    pub is_playing: bool,
}

/// Look up parent PID on macOS via `proc_pidinfo(PROC_PIDTBSDINFO)`.
fn parent_pid(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let ret = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            size,
        )
    };
    if ret == size {
        let ppid = info.pbi_ppid as i32;
        if ppid > 1 && ppid != pid {
            return Some(ppid);
        }
    }
    None
}

/// Get full executable path of a PID via `proc_pidpath`.
fn process_path(pid: i32) -> Option<String> {
    let mut buf = [0u8; 4096];
    let ret = unsafe {
        libc::proc_pidpath(
            pid,
            buf.as_mut_ptr() as *mut libc::c_void,
            buf.len() as u32,
        )
    };
    if ret > 0 {
        std::str::from_utf8(&buf[..ret as usize])
            .ok()
            .map(|s| s.to_string())
    } else {
        None
    }
}

/// Extract the outermost `.app` bundle path from an executable path
/// (e.g. `/Applications/LINE.app/Contents/XPCServices/...` -> `/Applications/LINE.app`).
pub fn outermost_app_bundle_path(exec_path: &str) -> Option<String> {
    let idx = exec_path.find(".app/")?;
    Some(exec_path[..idx + 4].to_string())
}

/// Match a running GUI application by its `.app` bundle path.
fn running_app_for_bundle_path(app_path: &str) -> Option<(String, String, i32)> {
    let workspace = NSWorkspace::sharedWorkspace();
    let apps = workspace.runningApplications();
    let target = Path::new(app_path);

    for app in apps.iter() {
        let Some(url) = app.bundleURL() else { continue };
        let Some(path_ns) = url.path() else { continue };
        if Path::new(&path_ns.to_string()) == target {
            let bundle = app.bundleIdentifier().map(|s| s.to_string());
            let name = app.localizedName().map(|s| s.to_string());
            let pid = app.processIdentifier();
            if let Some(b) = bundle {
                let display = name.unwrap_or_else(|| short_name_from_bundle(&b));
                return Some((b, display, pid));
            }
        }
    }
    None
}

/// Resolve a helper/XPC/renderer PID to its owning GUI app `(key, name, representative_pid, is_gui_app)`.
fn resolve_owner_app(pid: i32, ca_bundle_id: Option<String>) -> (String, String, i32, bool) {
    // 1. Check executable path for an enclosing `.app` bundle (handles XPC services whose ppid == 1).
    if let Some(exec_path) = process_path(pid) {
        if let Some(app_bundle_path) = outermost_app_bundle_path(&exec_path) {
            if let Some((b, name, owner_pid)) = running_app_for_bundle_path(&app_bundle_path) {
                return (b, name, owner_pid, true);
            }
        }
    }

    // 2. Walk up the parent process chain looking for a Regular GUI app.
    let mut cur = pid;
    let mut best_any: Option<(String, String, i32, bool)> = None;

    for _ in 0..8 {
        if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(cur) {
            let bundle = app.bundleIdentifier().map(|s| s.to_string());
            let name = app.localizedName().map(|s| s.to_string());
            let policy = app.activationPolicy();

            if let Some(ref b) = bundle {
                let display_name = name.clone().unwrap_or_else(|| short_name_from_bundle(b));
                if policy == NSApplicationActivationPolicy::Regular {
                    return (b.clone(), display_name, cur, true);
                }
                if best_any.is_none() {
                    let is_ui = policy == NSApplicationActivationPolicy::Accessory;
                    best_any = Some((b.clone(), display_name, cur, is_ui));
                }
            }
        }
        match parent_pid(cur) {
            Some(ppid) => cur = ppid,
            None => break,
        }
    }

    if let Some(found) = best_any {
        return found;
    }

    if let Some(bid) = ca_bundle_id {
        let name = short_name_from_bundle(&bid);
        return (bid, name, pid, false);
    }

    (format!("pid:{pid}"), format!("Process {pid}"), pid, false)
}

pub fn short_name_from_bundle(bundle_id: &str) -> String {
    bundle_id
        .rsplit('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(bundle_id)
        .to_string()
}

/// Discover all audio-capable apps from Core Audio and group helper/XPC subprocesses under their parent app.
pub fn discover_audio_apps() -> Vec<AudioApp> {
    let my_pid = std::process::id() as i32;
    let raw_objects = coreaudio::list_process_objects();

    let mut grouped: BTreeMap<String, AudioApp> = BTreeMap::new();

    for oid in raw_objects {
        let Some(pid) = coreaudio::process_pid(oid) else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        let ca_bundle = coreaudio::process_bundle_id(oid);
        let is_playing = coreaudio::process_is_running_output(oid);

        let (key, name, owner_pid, is_gui_app) = resolve_owner_app(pid, ca_bundle);

        // Hide idle non-GUI background daemons (systemsoundserverd, unlabeled pids, etc.)
        if !is_playing && !is_gui_app && !is_user_facing_apple_app(&key) {
            continue;
        }
        if key.starts_with("com.apple.") && !is_playing && !is_user_facing_apple_app(&key) {
            continue;
        }

        let entry = grouped.entry(key.clone()).or_insert_with(|| AudioApp {
            key,
            name,
            pid: owner_pid,
            process_object_ids: Vec::new(),
            is_playing: false,
        });
        if !entry.process_object_ids.contains(&oid) {
            entry.process_object_ids.push(oid);
        }
        entry.is_playing |= is_playing;
    }

    let mut apps: Vec<AudioApp> = grouped.into_values().collect();
    apps.sort_by(|a, b| {
        b.is_playing
            .cmp(&a.is_playing)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    apps
}

fn is_user_facing_apple_app(bundle_id: &str) -> bool {
    matches!(
        bundle_id,
        "com.apple.Safari"
            | "com.apple.Music"
            | "com.apple.TV"
            | "com.apple.podcasts"
            | "com.apple.FaceTime"
            | "com.apple.QuickTimePlayerX"
            | "com.apple.VoiceMemos"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_name_extracts_last_component() {
        assert_eq!(short_name_from_bundle("com.apple.Safari"), "Safari");
        assert_eq!(short_name_from_bundle("Spotify"), "Spotify");
    }

    #[test]
    fn outermost_app_bundle_groups_xpc_services() {
        assert_eq!(
            outermost_app_bundle_path(
                "/Applications/LINE.app/Contents/XPCServices/LINE.AudioService.xpc/Contents/MacOS/LINE.AudioService"
            ),
            Some("/Applications/LINE.app".to_string())
        );
        assert_eq!(outermost_app_bundle_path("/usr/libexec/systemsoundserverd"), None);
    }
}
