use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crate::config::{AppVolumePref, MixerConfig};
use crate::coreaudio::{
    self, AudioBufferList, AudioDeviceID, AudioDeviceIOProcID, AudioObjectID,
    AudioObjectPropertyAddress, AudioTimeStamp, OSStatus, MAX_AUDIO_BUFFERS,
};
use crate::dsp::{self, GainState};
use crate::process::{self, AudioApp};

static NEXT_AGG_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Real-time Core Audio IO callback. Strictly lock-free and allocation-free.
unsafe extern "C" fn mixer_io_proc(
    _device: AudioObjectID,
    _now: *const AudioTimeStamp,
    in_input_data: *const AudioBufferList,
    _in_input_time: *const AudioTimeStamp,
    out_output_data: *mut AudioBufferList,
    _in_output_time: *const AudioTimeStamp,
    in_client_data: *mut c_void,
) -> OSStatus {
    if in_client_data.is_null() {
        return 0;
    }
    let state = unsafe { &*(in_client_data as *const GainState) };

    let mut in_storage: [(usize, &[f32]); MAX_AUDIO_BUFFERS] = [(0, &[]); MAX_AUDIO_BUFFERS];
    let mut out_storage: [(usize, &mut [f32]); MAX_AUDIO_BUFFERS] =
        std::array::from_fn(|_| (0, &mut [][..]));

    let in_count = unsafe { coreaudio::extract_input_buffers(in_input_data, &mut in_storage) };
    let out_count = unsafe { coreaudio::extract_output_buffers(out_output_data, &mut out_storage) };

    dsp::process_buffers(
        &in_storage[..in_count],
        &mut out_storage[..out_count],
        state,
    );
    0
}

struct ActiveTap {
    process_object_ids: Vec<AudioObjectID>,
    output_device_uid: String,
    tap_id: AudioObjectID,
    aggregate_device_id: AudioDeviceID,
    io_proc_id: AudioDeviceIOProcID,
    gain_state_ptr: *mut GainState,
}

impl ActiveTap {
    fn start(
        app_key: &str,
        process_object_ids: Vec<AudioObjectID>,
        output_device_uid: String,
        pref: AppVolumePref,
    ) -> Result<Self, String> {
        if process_object_ids.is_empty() {
            return Err("No Core Audio process objects for app".to_string());
        }

        let seq = NEXT_AGG_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tap_name = format!("FeatherMixer Tap {app_key}");
        let (tap_id, tap_uuid) = coreaudio::create_process_tap(&tap_name, &process_object_ids)?;

        let agg_name = format!("FeatherMixer-{seq}");
        let agg_uid = format!("com.takyone.feathermixer.agg.{seq}.{tap_uuid}");

        let agg_id = match coreaudio::create_tap_aggregate_device(
            &agg_name,
            &agg_uid,
            &output_device_uid,
            &tap_uuid,
        ) {
            Ok(id) => id,
            Err(e) => {
                unsafe { coreaudio::AudioHardwareDestroyProcessTap(tap_id) };
                return Err(e);
            }
        };

        let gain_state_ptr = Box::into_raw(Box::new(GainState::new(pref.volume, pref.muted)));

        let mut io_proc_id: AudioDeviceIOProcID = std::ptr::null_mut();
        let status = unsafe {
            coreaudio::AudioDeviceCreateIOProcID(
                agg_id,
                mixer_io_proc,
                gain_state_ptr as *mut c_void,
                &mut io_proc_id,
            )
        };
        if status != 0 || io_proc_id.is_null() {
            unsafe {
                let _ = Box::from_raw(gain_state_ptr);
                coreaudio::AudioHardwareDestroyAggregateDevice(agg_id);
                coreaudio::AudioHardwareDestroyProcessTap(tap_id);
            }
            return Err(format!("AudioDeviceCreateIOProcID failed: OSStatus {status}"));
        }

        let start_status = unsafe { coreaudio::AudioDeviceStart(agg_id, io_proc_id) };
        if start_status != 0 {
            unsafe {
                coreaudio::AudioDeviceDestroyIOProcID(agg_id, io_proc_id);
                let _ = Box::from_raw(gain_state_ptr);
                coreaudio::AudioHardwareDestroyAggregateDevice(agg_id);
                coreaudio::AudioHardwareDestroyProcessTap(tap_id);
            }
            return Err(format!("AudioDeviceStart failed: OSStatus {start_status}"));
        }

        Ok(Self {
            process_object_ids,
            output_device_uid,
            tap_id,
            aggregate_device_id: agg_id,
            io_proc_id,
            gain_state_ptr,
        })
    }

    fn update_gain(&self, pref: AppVolumePref) {
        let state = unsafe { &*self.gain_state_ptr };
        state.set(pref.volume, pref.muted);
    }

    fn looks_silenced_by_permission(&self) -> bool {
        let state = unsafe { &*self.gain_state_ptr };
        state.looks_silenced_by_permission()
    }
}

impl Drop for ActiveTap {
    fn drop(&mut self) {
        unsafe {
            let _ = coreaudio::AudioDeviceStop(self.aggregate_device_id, self.io_proc_id);
            let _ = coreaudio::AudioDeviceDestroyIOProcID(self.aggregate_device_id, self.io_proc_id);
            let _ = coreaudio::AudioHardwareDestroyAggregateDevice(self.aggregate_device_id);
            let _ = coreaudio::AudioHardwareDestroyProcessTap(self.tap_id);
            // Safe to free after IOProc has been stopped and destroyed.
            let _ = Box::from_raw(self.gain_state_ptr);
        }
    }
}

struct ListenerFlags {
    output_changed: AtomicBool,
    processes_changed: AtomicBool,
}

unsafe extern "C" fn coreaudio_property_listener(
    _object_id: AudioObjectID,
    num_addresses: u32,
    addresses: *const AudioObjectPropertyAddress,
    client_data: *mut c_void,
) -> OSStatus {
    if client_data.is_null() || addresses.is_null() {
        return 0;
    }
    let flags = unsafe { &*(client_data as *const ListenerFlags) };
    let slice = unsafe { std::slice::from_raw_parts(addresses, num_addresses as usize) };
    for addr in slice {
        if addr.m_selector == coreaudio::kAudioHardwarePropertyDefaultOutputDevice {
            flags.output_changed.store(true, Ordering::Release);
        } else if addr.m_selector == coreaudio::kAudioHardwarePropertyProcessObjectList {
            flags.processes_changed.store(true, Ordering::Release);
        }
    }
    0
}

pub struct TapEngine {
    pub config: MixerConfig,
    pub apps: Vec<AudioApp>,
    active_taps: HashMap<String, ActiveTap>,
    pub last_error: Option<String>,
    listener_flags: Arc<ListenerFlags>,
    listener_ctx: *mut c_void,
}

impl TapEngine {
    pub fn new() -> Self {
        let config = MixerConfig::load();
        let listener_flags = Arc::new(ListenerFlags {
            output_changed: AtomicBool::new(false),
            processes_changed: AtomicBool::new(false),
        });
        let listener_ctx = Arc::into_raw(Arc::clone(&listener_flags)) as *mut c_void;

        // Register Core Audio event listeners (zero-polling event notifications).
        let out_addr = AudioObjectPropertyAddress {
            m_selector: coreaudio::kAudioHardwarePropertyDefaultOutputDevice,
            m_scope: coreaudio::kAudioObjectPropertyScopeGlobal,
            m_element: coreaudio::kAudioObjectPropertyElementMain,
        };
        let proc_addr = AudioObjectPropertyAddress {
            m_selector: coreaudio::kAudioHardwarePropertyProcessObjectList,
            m_scope: coreaudio::kAudioObjectPropertyScopeGlobal,
            m_element: coreaudio::kAudioObjectPropertyElementMain,
        };
        unsafe {
            let _ = coreaudio::AudioObjectAddPropertyListener(
                coreaudio::kAudioObjectSystemObject,
                &out_addr,
                coreaudio_property_listener,
                listener_ctx,
            );
            let _ = coreaudio::AudioObjectAddPropertyListener(
                coreaudio::kAudioObjectSystemObject,
                &proc_addr,
                coreaudio_property_listener,
                listener_ctx,
            );
        }

        let mut engine = Self {
            config,
            apps: Vec::new(),
            active_taps: HashMap::new(),
            last_error: None,
            listener_flags,
            listener_ctx,
        };
        engine.refresh_apps_and_sync_taps();
        engine
    }

    pub fn active_tap_count(&self) -> usize {
        self.active_taps.len()
    }

    pub fn current_output_device_name(&self) -> String {
        coreaudio::default_output_device()
            .map(coreaudio::device_name)
            .unwrap_or_else(|_| "No Output Device".to_string())
    }

    pub fn any_tap_looks_silenced(&self) -> bool {
        self.active_taps
            .values()
            .any(|t| t.looks_silenced_by_permission())
    }

    /// Check Core Audio property change flags and reconcile taps if needed.
    /// Returns true if anything changed.
    pub fn poll_coreaudio_events(&mut self) -> bool {
        let out_changed = self
            .listener_flags
            .output_changed
            .swap(false, Ordering::AcqRel);
        let proc_changed = self
            .listener_flags
            .processes_changed
            .swap(false, Ordering::AcqRel);

        if out_changed || proc_changed {
            self.refresh_apps_and_sync_taps();
            true
        } else {
            false
        }
    }

    pub fn refresh_apps_and_sync_taps(&mut self) {
        self.apps = process::discover_audio_apps();
        let output_uid = coreaudio::default_output_device()
            .and_then(coreaudio::device_uid)
            .ok();

        // Remove taps whose apps are no longer present or whose preference returned to 100%.
        let live_keys: HashMap<String, Vec<AudioObjectID>> = self
            .apps
            .iter()
            .map(|a| (a.key.clone(), a.process_object_ids.clone()))
            .collect();

        self.active_taps.retain(|key, tap| {
            let pref = self.config.get(key);
            if !pref.needs_tap() {
                return false;
            }
            let Some(oids) = live_keys.get(key) else {
                return false;
            };
            let uid_matches = output_uid
                .as_deref()
                .is_some_and(|u| u == tap.output_device_uid);
            uid_matches && &tap.process_object_ids == oids
        });

        // Start taps for any live app that has a non-100% saved preference.
        if let Some(uid) = output_uid {
            for app in &self.apps {
                let pref = self.config.get(&app.key);
                if pref.needs_tap() && !self.active_taps.contains_key(&app.key) {
                    match ActiveTap::start(
                        &app.key,
                        app.process_object_ids.clone(),
                        uid.clone(),
                        pref,
                    ) {
                        Ok(tap) => {
                            self.active_taps.insert(app.key.clone(), tap);
                            self.last_error = None;
                        }
                        Err(err) => {
                            self.last_error = Some(err);
                        }
                    }
                }
            }
        }
    }

    pub fn set_app_pref(&mut self, app_key: &str, pref: AppVolumePref) {
        let pref = AppVolumePref::clamped(pref.volume, pref.muted);
        self.config.set(app_key, pref);
        self.config.save();

        if !pref.needs_tap() {
            // Release tap immediately -> zero overhead!
            self.active_taps.remove(app_key);
            return;
        }

        if let Some(tap) = self.active_taps.get(app_key) {
            tap.update_gain(pref);
            return;
        }

        let Some(app) = self.apps.iter().find(|a| a.key == app_key).cloned() else {
            return;
        };
        let Ok(output_dev) = coreaudio::default_output_device() else {
            self.last_error = Some("No default output audio device found".to_string());
            return;
        };
        let Ok(output_uid) = coreaudio::device_uid(output_dev) else {
            self.last_error = Some("Failed to read output device UID".to_string());
            return;
        };

        match ActiveTap::start(&app.key, app.process_object_ids, output_uid, pref) {
            Ok(tap) => {
                self.active_taps.insert(app.key, tap);
                self.last_error = None;
            }
            Err(err) => {
                self.last_error = Some(err);
            }
        }
    }

    pub fn reset_all(&mut self) {
        self.config.reset_all();
        self.config.save();
        self.active_taps.clear();
        self.last_error = None;
    }
}

impl Drop for TapEngine {
    fn drop(&mut self) {
        self.active_taps.clear();
        let out_addr = AudioObjectPropertyAddress {
            m_selector: coreaudio::kAudioHardwarePropertyDefaultOutputDevice,
            m_scope: coreaudio::kAudioObjectPropertyScopeGlobal,
            m_element: coreaudio::kAudioObjectPropertyElementMain,
        };
        let proc_addr = AudioObjectPropertyAddress {
            m_selector: coreaudio::kAudioHardwarePropertyProcessObjectList,
            m_scope: coreaudio::kAudioObjectPropertyScopeGlobal,
            m_element: coreaudio::kAudioObjectPropertyElementMain,
        };
        unsafe {
            let _ = coreaudio::AudioObjectRemovePropertyListener(
                coreaudio::kAudioObjectSystemObject,
                &out_addr,
                coreaudio_property_listener,
                self.listener_ctx,
            );
            let _ = coreaudio::AudioObjectRemovePropertyListener(
                coreaudio::kAudioObjectSystemObject,
                &proc_addr,
                coreaudio_property_listener,
                self.listener_ctx,
            );
            let _ = Arc::from_raw(self.listener_ctx as *const ListenerFlags);
        }
    }
}
