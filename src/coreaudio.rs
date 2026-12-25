#![allow(non_upper_case_globals, dead_code)]

use std::ffi::c_void;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{msg_send, sel, ClassType};
use objc2_core_foundation::{CFDictionary, CFRetained, CFString};
use objc2_foundation::{NSArray, NSMutableArray, NSMutableDictionary, NSNumber, NSString};

pub type OSStatus = i32;
pub type AudioObjectID = u32;
pub type AudioDeviceID = AudioObjectID;
pub type AudioDeviceIOProcID = *mut c_void;

pub const kAudioObjectUnknown: AudioObjectID = 0;
pub const kAudioObjectSystemObject: AudioObjectID = 1;

pub const fn fourcc(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}

pub const kAudioObjectPropertyScopeGlobal: u32 = fourcc(b"glob");
pub const kAudioObjectPropertyScopeOutput: u32 = fourcc(b"outp");
pub const kAudioObjectPropertyElementMain: u32 = 0;

pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = fourcc(b"dOut");
pub const kAudioHardwarePropertyProcessObjectList: u32 = fourcc(b"prs#");
pub const kAudioHardwarePropertyTranslatePIDToProcessObject: u32 = fourcc(b"id2p");

pub const kAudioDevicePropertyDeviceUID: u32 = fourcc(b"uid ");
pub const kAudioObjectPropertyName: u32 = fourcc(b"lnam");

pub const kAudioProcessPropertyPID: u32 = fourcc(b"ppid");
pub const kAudioProcessPropertyBundleID: u32 = fourcc(b"pbid");
pub const kAudioProcessPropertyIsRunningOutput: u32 = fourcc(b"piro");

pub const CATapMutedWhenTapped: isize = 2;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioObjectPropertyAddress {
    pub m_selector: u32,
    pub m_scope: u32,
    pub m_element: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioBuffer {
    pub m_number_channels: u32,
    pub m_data_byte_size: u32,
    pub m_data: *mut c_void,
}

#[repr(C)]
pub struct AudioBufferList {
    pub m_number_buffers: u32,
    pub m_buffers: [AudioBuffer; 1],
}

#[repr(C)]
pub struct AudioTimeStamp {
    pub m_sample_time: f64,
    pub m_host_time: u64,
    pub m_rate_scalar: f64,
    pub m_word_clock_time: u64,
    pub m_smpte_time: [u8; 24],
    pub m_flags: u32,
    pub m_reserved: u32,
}

pub type AudioDeviceIOProc = unsafe extern "C" fn(
    in_device: AudioObjectID,
    in_now: *const AudioTimeStamp,
    in_input_data: *const AudioBufferList,
    in_input_time: *const AudioTimeStamp,
    out_output_data: *mut AudioBufferList,
    in_output_time: *const AudioTimeStamp,
    in_client_data: *mut c_void,
) -> OSStatus;

pub type AudioObjectPropertyListenerProc = unsafe extern "C" fn(
    in_object_id: AudioObjectID,
    in_number_addresses: u32,
    in_addresses: *const AudioObjectPropertyAddress,
    in_client_data: *mut c_void,
) -> OSStatus;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    pub fn AudioObjectGetPropertyDataSize(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        out_data_size: *mut u32,
    ) -> OSStatus;

    pub fn AudioObjectGetPropertyData(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        io_data_size: *mut u32,
        out_data: *mut c_void,
    ) -> OSStatus;

    pub fn AudioObjectAddPropertyListener(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_listener: AudioObjectPropertyListenerProc,
        in_client_data: *mut c_void,
    ) -> OSStatus;

    pub fn AudioObjectRemovePropertyListener(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_listener: AudioObjectPropertyListenerProc,
        in_client_data: *mut c_void,
    ) -> OSStatus;

    pub fn AudioHardwareCreateProcessTap(
        in_description: *const AnyObject,
        out_tap_id: *mut AudioObjectID,
    ) -> OSStatus;

    pub fn AudioHardwareDestroyProcessTap(in_tap_id: AudioObjectID) -> OSStatus;

    pub fn AudioHardwareCreateAggregateDevice(
        in_description: *const CFDictionary,
        out_device_id: *mut AudioDeviceID,
    ) -> OSStatus;

    pub fn AudioHardwareDestroyAggregateDevice(in_device_id: AudioDeviceID) -> OSStatus;

    pub fn AudioDeviceCreateIOProcID(
        in_device: AudioDeviceID,
        in_proc: AudioDeviceIOProc,
        in_client_data: *mut c_void,
        out_io_proc_id: *mut AudioDeviceIOProcID,
    ) -> OSStatus;

    pub fn AudioDeviceDestroyIOProcID(
        in_device: AudioDeviceID,
        in_io_proc_id: AudioDeviceIOProcID,
    ) -> OSStatus;

    pub fn AudioDeviceStart(
        in_device: AudioDeviceID,
        in_proc_id: AudioDeviceIOProcID,
    ) -> OSStatus;

    pub fn AudioDeviceStop(in_device: AudioDeviceID, in_proc_id: AudioDeviceIOProcID) -> OSStatus;
}

pub fn default_output_device() -> Result<AudioDeviceID, OSStatus> {
    let addr = AudioObjectPropertyAddress {
        m_selector: kAudioHardwarePropertyDefaultOutputDevice,
        m_scope: kAudioObjectPropertyScopeGlobal,
        m_element: kAudioObjectPropertyElementMain,
    };
    let mut device_id: AudioDeviceID = kAudioObjectUnknown;
    let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &addr,
            0,
            ptr::null(),
            &mut size,
            &mut device_id as *mut _ as *mut c_void,
        )
    };
    if status == 0 && device_id != kAudioObjectUnknown {
        Ok(device_id)
    } else {
        Err(status)
    }
}

pub fn get_cfstring_property(
    object_id: AudioObjectID,
    selector: u32,
) -> Result<String, OSStatus> {
    let addr = AudioObjectPropertyAddress {
        m_selector: selector,
        m_scope: kAudioObjectPropertyScopeGlobal,
        m_element: kAudioObjectPropertyElementMain,
    };
    let mut cf_str: *const CFString = ptr::null();
    let mut size = std::mem::size_of::<*const CFString>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object_id,
            &addr,
            0,
            ptr::null(),
            &mut size,
            &mut cf_str as *mut _ as *mut c_void,
        )
    };
    if status != 0 || cf_str.is_null() {
        return Err(status);
    }
    let retained = unsafe { CFRetained::from_raw(ptr::NonNull::new_unchecked(cf_str as *mut CFString)) };
    Ok(retained.to_string())
}

pub fn device_uid(device_id: AudioDeviceID) -> Result<String, OSStatus> {
    get_cfstring_property(device_id, kAudioDevicePropertyDeviceUID)
}

pub fn device_name(device_id: AudioDeviceID) -> String {
    get_cfstring_property(device_id, kAudioObjectPropertyName)
        .unwrap_or_else(|_| "Default Output".to_string())
}

pub fn list_process_objects() -> Vec<AudioObjectID> {
    let addr = AudioObjectPropertyAddress {
        m_selector: kAudioHardwarePropertyProcessObjectList,
        m_scope: kAudioObjectPropertyScopeGlobal,
        m_element: kAudioObjectPropertyElementMain,
    };
    let mut size: u32 = 0;
    let status = unsafe {
        AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &addr, 0, ptr::null(), &mut size)
    };
    if status != 0 || size == 0 {
        return Vec::new();
    }
    let count = size as usize / std::mem::size_of::<AudioObjectID>();
    let mut list = vec![0u32; count];
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &addr,
            0,
            ptr::null(),
            &mut size,
            list.as_mut_ptr() as *mut c_void,
        )
    };
    if status == 0 {
        list
    } else {
        Vec::new()
    }
}

pub fn process_pid(object_id: AudioObjectID) -> Option<i32> {
    let addr = AudioObjectPropertyAddress {
        m_selector: kAudioProcessPropertyPID,
        m_scope: kAudioObjectPropertyScopeGlobal,
        m_element: kAudioObjectPropertyElementMain,
    };
    let mut pid: i32 = 0;
    let mut size = std::mem::size_of::<i32>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object_id,
            &addr,
            0,
            ptr::null(),
            &mut size,
            &mut pid as *mut _ as *mut c_void,
        )
    };
    if status == 0 && pid > 0 {
        Some(pid)
    } else {
        None
    }
}

pub fn process_bundle_id(object_id: AudioObjectID) -> Option<String> {
    get_cfstring_property(object_id, kAudioProcessPropertyBundleID)
        .ok()
        .filter(|s| !s.is_empty())
}

pub fn process_is_running_output(object_id: AudioObjectID) -> bool {
    let addr = AudioObjectPropertyAddress {
        m_selector: kAudioProcessPropertyIsRunningOutput,
        m_scope: kAudioObjectPropertyScopeGlobal,
        m_element: kAudioObjectPropertyElementMain,
    };
    let mut running: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object_id,
            &addr,
            0,
            ptr::null(),
            &mut size,
            &mut running as *mut _ as *mut c_void,
        )
    };
    status == 0 && running != 0
}

/// Create a Core Audio Process Tap for the given process AudioObjectIDs.
/// Returns `(tap_id, tap_uuid_string)`.
pub fn create_process_tap(
    name: &str,
    process_object_ids: &[AudioObjectID],
) -> Result<(AudioObjectID, String), String> {
    let cls = AnyClass::get(c"CATapDescription")
        .ok_or_else(|| "CATapDescription requires macOS 14.2 or later".to_string())?;

    let nums = NSMutableArray::<NSNumber>::new();
    for &oid in process_object_ids {
        let num = NSNumber::new_u32(oid);
        nums.addObject(&num);
    }
    let ns_array: &NSArray<NSNumber> = &nums;

    let desc: Retained<AnyObject> = unsafe {
        let alloc: *mut AnyObject = msg_send![cls, alloc];
        let obj: *mut AnyObject = msg_send![alloc, initStereoMixdownOfProcesses: ns_array];
        Retained::from_raw(obj).ok_or_else(|| "Failed to init CATapDescription".to_string())?
    };

    unsafe {
        let ns_name = NSString::from_str(name);
        let _: () = msg_send![&*desc, setName: &*ns_name];
        let _: () = msg_send![&*desc, setPrivate: Bool::YES];
        let _: () = msg_send![&*desc, setMuteBehavior: CATapMutedWhenTapped];

        // CRITICAL on macOS 26/27+: disable CoreAudio's bundle-ID auto-restore!
        // By default `isProcessRestoreEnabled` is YES, which causes coreaudiod to
        // match processes by `kAudioProcessPropertyBundleID`. Since Safari AND every
        // Safari Web App (e.g. YT Music) share `com.apple.WebKit.GPU`, leaving restore
        // enabled binds both apps to the same tap! TapEngine manages process lifecycle
        // strictly by exact AudioObjectID instead.
        let restore_sel = sel!(setProcessRestoreEnabled:);
        let has_restore: bool = msg_send![&*desc, respondsToSelector: restore_sel];
        if has_restore {
            let _: () = msg_send![&*desc, setProcessRestoreEnabled: Bool::NO];
        }
    }

    let uuid_str: String = unsafe {
        let uuid: *mut AnyObject = msg_send![&*desc, UUID];
        if uuid.is_null() {
            return Err("CATapDescription returned null UUID".to_string());
        }
        let s: Retained<NSString> = msg_send![uuid, UUIDString];
        s.to_string()
    };

    let mut tap_id: AudioObjectID = kAudioObjectUnknown;
    let status = unsafe { AudioHardwareCreateProcessTap(&*desc, &mut tap_id) };
    if status != 0 || tap_id == kAudioObjectUnknown {
        return Err(format!("AudioHardwareCreateProcessTap failed: OSStatus {status}"));
    }

    Ok((tap_id, uuid_str))
}

/// Create a private Aggregate Device combining the Process Tap (input) and output device (output).
pub fn create_tap_aggregate_device(
    name: &str,
    uid: &str,
    output_device_uid: &str,
    tap_uuid: &str,
) -> Result<AudioDeviceID, String> {
    unsafe {
        let dict = NSMutableDictionary::<NSString, AnyObject>::new();

        let set_str = |d: &NSMutableDictionary<NSString, AnyObject>, k: &str, v: &str| {
            let key = NSString::from_str(k);
            let val = NSString::from_str(v);
            let _: () = msg_send![d, setObject: &*val, forKey: &*key];
        };
        let set_bool = |d: &NSMutableDictionary<NSString, AnyObject>, k: &str, v: bool| {
            let key = NSString::from_str(k);
            let val = NSNumber::new_bool(v);
            let _: () = msg_send![d, setObject: &*val, forKey: &*key];
        };

        set_str(&dict, "name", name);
        set_str(&dict, "uid", uid);
        set_bool(&dict, "private", true);
        set_bool(&dict, "stacked", false);
        set_bool(&dict, "tapautostart", true);
        set_str(&dict, "master", output_device_uid);
        set_str(&dict, "clock", output_device_uid);

        // subdevices: [{ "uid": output_device_uid }]
        let sub_dev = NSMutableDictionary::<NSString, AnyObject>::new();
        set_str(&sub_dev, "uid", output_device_uid);
        let sub_devs = NSMutableArray::<AnyObject>::new();
        let _: () = msg_send![&sub_devs, addObject: &*sub_dev];
        let sub_key = NSString::from_str("subdevices");
        let _: () = msg_send![&dict, setObject: &*sub_devs, forKey: &*sub_key];

        // taps: [{ "uid": tap_uuid, "drift": true }]
        let sub_tap = NSMutableDictionary::<NSString, AnyObject>::new();
        set_str(&sub_tap, "uid", tap_uuid);
        set_bool(&sub_tap, "drift", true);
        let taps = NSMutableArray::<AnyObject>::new();
        let _: () = msg_send![&taps, addObject: &*sub_tap];
        let tap_key = NSString::from_str("taps");
        let _: () = msg_send![&dict, setObject: &*taps, forKey: &*tap_key];

        // Toll-free bridged NSDictionary -> CFDictionaryRef
        let cf_dict_ptr = Retained::as_ptr(&dict) as *const CFDictionary;
        let mut agg_id: AudioDeviceID = kAudioObjectUnknown;
        let status = AudioHardwareCreateAggregateDevice(cf_dict_ptr, &mut agg_id);
        if status != 0 || agg_id == kAudioObjectUnknown {
            return Err(format!(
                "AudioHardwareCreateAggregateDevice failed: OSStatus {status}"
            ));
        }
        Ok(agg_id)
    }
}

/// Helper to safely read an AudioBufferList as a Vec of (channels, &[f32]).
/// Only allocates nothing if caller uses a fixed stack buffer; here we use a small stack array (max 16 buffers).
pub const MAX_AUDIO_BUFFERS: usize = 16;

pub unsafe fn extract_input_buffers<'a, 'b>(
    list: *const AudioBufferList,
    storage: &'b mut [(usize, &'a [f32]); MAX_AUDIO_BUFFERS],
) -> usize {
    if list.is_null() {
        return 0;
    }
    let count = unsafe { (*list).m_number_buffers as usize }.min(MAX_AUDIO_BUFFERS);
    let base = unsafe { (*list).m_buffers.as_ptr() };
    let mut written = 0;
    for i in 0..count {
        let buf = unsafe { *base.add(i) };
        if buf.m_data.is_null() || buf.m_data_byte_size == 0 {
            continue;
        }
        let samples = buf.m_data_byte_size as usize / std::mem::size_of::<f32>();
        let slice = unsafe { std::slice::from_raw_parts(buf.m_data as *const f32, samples) };
        storage[written] = (buf.m_number_channels.max(1) as usize, slice);
        written += 1;
    }
    written
}

pub unsafe fn extract_output_buffers<'a, 'b>(
    list: *mut AudioBufferList,
    storage: &'b mut [(usize, &'a mut [f32]); MAX_AUDIO_BUFFERS],
) -> usize {
    if list.is_null() {
        return 0;
    }
    let count = unsafe { (*list).m_number_buffers as usize }.min(MAX_AUDIO_BUFFERS);
    let base = unsafe { (*list).m_buffers.as_mut_ptr() };
    let mut written = 0;
    for i in 0..count {
        let buf = unsafe { *base.add(i) };
        if buf.m_data.is_null() || buf.m_data_byte_size == 0 {
            continue;
        }
        let samples = buf.m_data_byte_size as usize / std::mem::size_of::<f32>();
        let slice = unsafe { std::slice::from_raw_parts_mut(buf.m_data as *mut f32, samples) };
        storage[written] = (buf.m_number_channels.max(1) as usize, slice);
        written += 1;
    }
    written
}

// Keep unused import clean if ClassType is not directly needed
#[allow(dead_code)]
fn _assert_class_type<T: ClassType>() {}
