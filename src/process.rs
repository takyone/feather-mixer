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

#[derive(Debug, Clone)]
struct RunningAppInfo {
    pid: i32,
    bundle_id: String,
    localized_name: String,
    bundle_path: Option<String>,
    is_regular: bool,
    is_accessory: bool,
}

/// Snapshot running GUI / accessory apps once per discovery pass to avoid redundant Workspace IPC.
fn snapshot_running_apps() -> Vec<RunningAppInfo> {
    let workspace = NSWorkspace::sharedWorkspace();
    let apps = workspace.runningApplications();
    let mut out = Vec::with_capacity(apps.len());

    for app in apps.iter() {
        let Some(bundle_id) = app.bundleIdentifier().map(|s| s.to_string()) else {
            continue;
        };
        let localized_name = app
            .localizedName()
            .map(|s| s.to_string())
            .unwrap_or_else(|| short_name_from_bundle(&bundle_id));
        let bundle_path = app
            .bundleURL()
            .and_then(|u| u.path())
            .map(|p| p.to_string());
        let policy = app.activationPolicy();
        out.push(RunningAppInfo {
            pid: app.processIdentifier(),
            bundle_id,
            localized_name,
            bundle_path,
            is_regular: policy == NSApplicationActivationPolicy::Regular,
            is_accessory: policy == NSApplicationActivationPolicy::Accessory,
        });
    }
    out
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

/// Strip known WebKit helper suffixes (English & Japanese) to recover the host app display name.
pub fn strip_webkit_suffix(name: &str) -> Option<&str> {
    const SUFFIXES: &[&str] = &[
        " Graphics and Media",
        " グラフィックスとメディア",
        " Web Content",
        "のウェブコンテンツ",
        " Networking",
        " ネットワーク",
        " Media",
    ];
    for suffix in SUFFIXES {
        if let Some(prefix) = name.strip_suffix(suffix) {
            let trimmed = prefix.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

/// Extract parenthesized host app name such as `ShareSheetUI（TheBoringNotch）` or `AutoFill (Safari)`.
pub fn extract_parenthesized_host(name: &str) -> Option<&str> {
    for (open, close) in [('（', '）'), ('(', ')')] {
        if let Some(rest) = name.strip_suffix(close) {
            if let Some(start) = rest.rfind(open) {
                let inner = rest[start + open.len_utf8()..].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}

fn is_webkit_bundle(bundle_id: &str) -> bool {
    bundle_id.starts_with("com.apple.WebKit.")
}

fn is_webkit_boundary(ch: char) -> bool {
    matches!(ch, ' ' | 'の' | '(' | '（' | ':' | '—' | '–' | '-')
}

/// Match a WebKit XPC helper (e.g. `Safari Graphics and Media`, `AI Studio Graphics and Media`,
/// `Safariのウェブコンテンツ`) back to its owning GUI/Accessory app.
fn resolve_webkit_host_app(
    helper_name: &str,
    helper_bundle_id: &str,
    running_apps: &[RunningAppInfo],
) -> Option<(String, String, i32, bool)> {
    let is_wk = is_webkit_bundle(helper_bundle_id);
    let stripped = strip_webkit_suffix(helper_name);
    if !is_wk && stripped.is_none() {
        return None;
    }

    let find_exact = |candidate: &str| -> Option<&RunningAppInfo> {
        running_apps
            .iter()
            .filter(|a| {
                !is_webkit_bundle(&a.bundle_id)
                    && (a.is_regular || a.is_accessory)
                    && a.localized_name == candidate
            })
            .max_by_key(|a| a.is_regular)
    };

    // 1. Exact localizedName match after stripping known WebKit helper suffixes.
    if let Some(candidate) = stripped {
        if let Some(host) = find_exact(candidate) {
            return Some((
                host.bundle_id.clone(),
                host.localized_name.clone(),
                host.pid,
                true,
            ));
        }
        // 2. Parenthesized host inside e.g. `ShareSheetUI（TheBoringNotch）`.
        if let Some(inner) = extract_parenthesized_host(candidate) {
            if let Some(host) = find_exact(inner) {
                return Some((
                    host.bundle_id.clone(),
                    host.localized_name.clone(),
                    host.pid,
                    true,
                ));
            }
        }
    }

    // 3. Locale-independent longest-prefix match for any `com.apple.WebKit.*` helper.
    if is_wk {
        let best_prefix = running_apps
            .iter()
            .filter(|a| {
                !is_webkit_bundle(&a.bundle_id)
                    && (a.is_regular || a.is_accessory)
                    && !a.localized_name.is_empty()
                    && helper_name.starts_with(&a.localized_name)
                    && helper_name[a.localized_name.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_webkit_boundary)
            })
            .max_by_key(|a| (a.is_regular, a.localized_name.len()));

        if let Some(host) = best_prefix {
            return Some((
                host.bundle_id.clone(),
                host.localized_name.clone(),
                host.pid,
                true,
            ));
        }

        // 4. Explicit Safari fallback if helper name starts with "Safari"
        if helper_name.starts_with("Safari") {
            if let Some(safari) = running_apps
                .iter()
                .find(|a| a.bundle_id == "com.apple.Safari")
            {
                return Some((
                    safari.bundle_id.clone(),
                    safari.localized_name.clone(),
                    safari.pid,
                    true,
                ));
            }
        }
    }

    None
}

/// Match a running GUI application by its `.app` bundle path from our pre-fetched snapshot.
fn running_app_for_bundle_path<'a>(
    app_path: &str,
    running_apps: &'a [RunningAppInfo],
) -> Option<&'a RunningAppInfo> {
    let target = Path::new(app_path);
    running_apps
        .iter()
        .filter(|a| {
            a.bundle_path
                .as_deref()
                .is_some_and(|p| Path::new(p) == target)
        })
        .max_by_key(|a| a.is_regular)
}

/// Resolve a helper/XPC/renderer PID to its owning GUI app `(key, name, representative_pid, is_gui_app)`.
fn resolve_owner_app(
    pid: i32,
    ca_bundle_id: Option<String>,
    running_apps: &[RunningAppInfo],
) -> (String, String, i32, bool) {
    // 1. Check executable path for an enclosing `.app` bundle (handles XPC services whose ppid == 1).
    if let Some(exec_path) = process_path(pid) {
        if let Some(app_bundle_path) = outermost_app_bundle_path(&exec_path) {
            if let Some(owner) = running_app_for_bundle_path(&app_bundle_path, running_apps) {
                return (
                    owner.bundle_id.clone(),
                    owner.localized_name.clone(),
                    owner.pid,
                    true,
                );
            }
        }
    }

    // 2. Map WebKit XPC processes (`Safari Graphics and Media`, `AI Studio Graphics and Media`, etc.)
    //    back to their owning app even though their executable lives inside WebKit.framework and ppid == 1.
    if let Some(direct) = running_apps.iter().find(|a| a.pid == pid) {
        if let Some(host) =
            resolve_webkit_host_app(&direct.localized_name, &direct.bundle_id, running_apps)
        {
            return host;
        }
    }

    // 3. Walk up the parent process chain looking for a Regular GUI app or WebKit host.
    let mut cur = pid;
    let mut best_any: Option<(String, String, i32, bool)> = None;

    for _ in 0..8 {
        if let Some(info) = running_apps.iter().find(|a| a.pid == cur) {
            if let Some(host) =
                resolve_webkit_host_app(&info.localized_name, &info.bundle_id, running_apps)
            {
                return host;
            }
            if info.is_regular {
                return (
                    info.bundle_id.clone(),
                    info.localized_name.clone(),
                    cur,
                    true,
                );
            }
            if best_any.is_none() {
                best_any = Some((
                    info.bundle_id.clone(),
                    info.localized_name.clone(),
                    cur,
                    info.is_accessory,
                ));
            }
        } else if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(cur)
        {
            let bundle = app.bundleIdentifier().map(|s| s.to_string());
            let name = app.localizedName().map(|s| s.to_string());
            let policy = app.activationPolicy();

            if let Some(ref b) = bundle {
                let display_name = name.clone().unwrap_or_else(|| short_name_from_bundle(b));
                if let Some(host) = resolve_webkit_host_app(&display_name, b, running_apps) {
                    return host;
                }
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

fn is_ignored_utility_bundle(bundle_id: &str) -> bool {
    matches!(
        bundle_id,
        "com.takyone.feather-mixer"
            | "com.takyone.feather-bar"
            | "com.takyone.feather-notch"
    )
}

/// Discover all audio-capable apps from Core Audio and group helper/XPC subprocesses under their parent app.
pub fn discover_audio_apps() -> Vec<AudioApp> {
    let my_pid = std::process::id() as i32;
    let raw_objects = coreaudio::list_process_objects();
    let running_apps = snapshot_running_apps();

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

        let (key, name, owner_pid, is_gui_app) =
            resolve_owner_app(pid, ca_bundle, &running_apps);

        if is_ignored_utility_bundle(&key) {
            continue;
        }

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

    let mut apps: Vec<AudioApp> = grouped
        .into_values()
        .map(|mut app| {
            app.process_object_ids.sort_unstable();
            app
        })
        .collect();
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
    ) || bundle_id.starts_with("com.apple.Safari.WebApp.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_running_apps() -> Vec<RunningAppInfo> {
        vec![
            RunningAppInfo {
                pid: 1213,
                bundle_id: "com.apple.Safari".to_string(),
                localized_name: "Safari".to_string(),
                bundle_path: Some("/System/Applications/Safari.app".to_string()),
                is_regular: true,
                is_accessory: false,
            },
            RunningAppInfo {
                pid: 2222,
                bundle_id: "com.apple.SafariTechnologyPreview".to_string(),
                localized_name: "Safari Technology Preview".to_string(),
                bundle_path: Some("/Applications/Safari Technology Preview.app".to_string()),
                is_regular: true,
                is_accessory: false,
            },
            RunningAppInfo {
                pid: 68690,
                bundle_id: "com.apple.Safari.WebApp.A02F70E2".to_string(),
                localized_name: "AI Studio".to_string(),
                bundle_path: Some("/Users/demo/Applications/AI Studio.app".to_string()),
                is_regular: true,
                is_accessory: false,
            },
            RunningAppInfo {
                pid: 7321,
                bundle_id: "jp.naver.line.mac".to_string(),
                localized_name: "LINE".to_string(),
                bundle_path: Some("/Applications/LINE.app".to_string()),
                is_regular: true,
                is_accessory: false,
            },
            RunningAppInfo {
                pid: 868,
                bundle_id: "theboringteam.boringnotch".to_string(),
                localized_name: "TheBoringNotch".to_string(),
                bundle_path: Some("/Applications/boringNotch.app".to_string()),
                is_regular: false,
                is_accessory: true,
            },
        ]
    }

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
        assert_eq!(
            outermost_app_bundle_path("/usr/libexec/systemsoundserverd"),
            None
        );
    }

    #[test]
    fn webkit_gpu_merges_into_safari_and_webapps() {
        let apps = mock_running_apps();

        let safari =
            resolve_webkit_host_app("Safari Graphics and Media", "com.apple.WebKit.GPU", &apps);
        assert_eq!(
            safari,
            Some((
                "com.apple.Safari".to_string(),
                "Safari".to_string(),
                1213,
                true
            ))
        );

        let safari_jp = resolve_webkit_host_app(
            "Safariのウェブコンテンツ",
            "com.apple.WebKit.WebContent",
            &apps,
        );
        assert_eq!(safari_jp.as_ref().map(|t| t.0.as_str()), Some("com.apple.Safari"));

        let stp = resolve_webkit_host_app(
            "Safari Technology Preview Graphics and Media",
            "com.apple.WebKit.GPU",
            &apps,
        );
        assert_eq!(
            stp.as_ref().map(|t| t.0.as_str()),
            Some("com.apple.SafariTechnologyPreview")
        );

        let webapp = resolve_webkit_host_app(
            "AI Studio Graphics and Media",
            "com.apple.WebKit.GPU",
            &apps,
        );
        assert_eq!(
            webapp.as_ref().map(|t| (t.0.as_str(), t.1.as_str())),
            Some(("com.apple.Safari.WebApp.A02F70E2", "AI Studio"))
        );

        let line =
            resolve_webkit_host_app("LINE Graphics and Media", "com.apple.WebKit.GPU", &apps);
        assert_eq!(line.as_ref().map(|t| t.0.as_str()), Some("jp.naver.line.mac"));

        let wrapped = resolve_webkit_host_app(
            "ShareSheetUI（TheBoringNotch） Graphics and Media",
            "com.apple.WebKit.GPU",
            &apps,
        );
        assert_eq!(
            wrapped.as_ref().map(|t| t.0.as_str()),
            Some("theboringteam.boringnotch")
        );

        // Locale-independent fallback (e.g., German macOS)
        let localized = resolve_webkit_host_app(
            "Safari – Grafik und Medien",
            "com.apple.WebKit.GPU",
            &apps,
        );
        assert_eq!(
            localized.as_ref().map(|t| t.0.as_str()),
            Some("com.apple.Safari")
        );
    }
}
